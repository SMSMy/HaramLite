import {
  constantTimeEqual,
  decryptPayload,
  encryptPayload,
  randomBase64Url,
  randomHex,
  sha256Hex,
} from './crypto';
import {
  type FetchFn,
  getManagedBotToken,
  replaceManagedBotToken,
  sendManagedBotRequest,
  sendPlainMessage,
} from './telegram';

export interface RateLimitBinding {
  limit(opts: { key: string }): Promise<{ success: boolean }>;
}

export interface Env {
  DB: D1Database;
  RL_START: RateLimitBinding;
  RL_POLL: RateLimitBinding;
  RL_REPLACE: RateLimitBinding;
  MANAGER_BOT_USERNAME: string;
  ROTATE_COOLDOWN_SECS?: string;
  ROTATE_LEASE_SECS?: string;
  MANAGER_BOT_TOKEN: string;
  WEBHOOK_SECRET: string;
  PAYLOAD_ENC_KEY: string;
}

export interface WorkerDeps {
  nowSec?: () => number;
  fetchFn?: FetchFn;
}

interface PairSessionRow {
  nonce: string;
  secret_hash: string;
  from_id: number | null;
  state: string;
  encrypted_payload: string | null;
  expires_at: number;
  delivery_expires_at: number | null;
}

interface ManagedBotRow {
  bot_user_id: number;
  owner_user_id: number;
  rotate_token_hash: string;
  next_rotate_token_hash: string | null;
  state: string;
  in_flight_until: number | null;
  last_attempt_at: number;
  last_success_at: number;
  encrypted_payload: string | null;
  delivery_expires_at: number | null;
}

interface TelegramUpdate {
  update_id?: number;
  message?: {
    from?: { id?: number; is_bot?: boolean };
    chat?: { id?: number; type?: string };
    text?: string;
  };
  managed_bot?: {
    user?: { id?: number };
    bot?: { id?: number };
  };
}

const SESSION_TTL_SECS = 300;
const DELIVERY_TTL_SECS = 300;
const DEFAULT_COOLDOWN_SECS = 60;
const DEFAULT_LEASE_SECS = 30;
const NONCE_RE = /^[0-9a-f]{32}$/;

function jsonResponse(
  body: Record<string, unknown>,
  status = 200,
  extraHeaders?: Record<string, string>,
): Response {
  const headers = new Headers({
    'Content-Type': 'application/json; charset=utf-8',
    'Cache-Control': 'no-store',
    'X-Content-Type-Options': 'nosniff',
  });
  if (extraHeaders) {
    for (const [k, v] of Object.entries(extraHeaders)) {
      headers.set(k, v);
    }
  }
  return new Response(JSON.stringify(body), { status, headers });
}

function parseBearer(req: Request): string | null {
  const raw = req.headers.get('Authorization');
  if (!raw) return null;
  const match = /^Bearer\s+([^\s]+)$/.exec(raw.trim());
  if (!match) return null;
  const token = match[1];
  if (!token || token.length > 256) return null;
  return token;
}

function parsePositiveInt(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isSafeInteger(v) || v <= 0) return null;
  return v;
}

function parsePositiveConfigInt(raw: string | undefined, fallback: number): number {
  if (!raw) return fallback;
  const n = Number.parseInt(raw, 10);
  return Number.isSafeInteger(n) && n > 0 ? n : fallback;
}

function getClientIp(req: Request): string {
  return req.headers.get('CF-Connecting-IP')?.trim() || 'unknown';
}

async function readJsonObject(req: Request): Promise<Record<string, unknown> | null> {
  try {
    const parsed = await req.json();
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      return null;
    }
    return parsed as Record<string, unknown>;
  } catch {
    return null;
  }
}

function requestIdFromNonce(nonce: string): number {
  const id = Number.parseInt(nonce.slice(0, 8), 16) | 0;
  return id === 0 ? 1 : id;
}

function pairAad(nonce: string): string {
  return `pair:${nonce}`;
}

function botAad(botUserId: number): string {
  return `bot:${botUserId}`;
}

async function handlePairStart(
  req: Request,
  env: Env,
  now: number,
): Promise<Response> {
  const rl = await env.RL_START.limit({ key: getClientIp(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, { 'Retry-After': '60' });
  }

  const nonce = randomHex(16); // 32 hex chars
  const secret = randomBase64Url(32); // 256-bit
  const secretHash = await sha256Hex(secret);
  const expiresAt = now + SESSION_TTL_SECS;

  await env.DB.prepare(
    `INSERT INTO pair_sessions (nonce, secret_hash, from_id, state, encrypted_payload, expires_at, delivery_expires_at)
     VALUES (?, ?, NULL, 'awaiting_start', NULL, ?, NULL)`,
  )
    .bind(nonce, secretHash, expiresAt)
    .run();

  const botUsername = env.MANAGER_BOT_USERNAME.replace(/^@+/, '');
  return jsonResponse({
    nonce,
    secret,
    qr_url: `https://t.me/${botUsername}?start=pair_${nonce}`,
    expires_in: SESSION_TTL_SECS,
  });
}

async function handleWebhook(
  req: Request,
  env: Env,
  now: number,
  fetchFn: FetchFn,
): Promise<Response> {
  const providedSecret = req.headers.get('X-Telegram-Bot-Api-Secret-Token') ?? '';
  if (!env.WEBHOOK_SECRET || !(await constantTimeEqual(providedSecret, env.WEBHOOK_SECRET))) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const body = (await readJsonObject(req)) as TelegramUpdate | null;
  if (!body) {
    return jsonResponse({ error: 'bad_request' }, 400);
  }

  // Case 1: /start pair_<nonce> in a private chat with the Manager Bot
  const msg = body.message;
  if (msg && typeof msg.text === 'string') {
    const fromId = parsePositiveInt(msg.from?.id);
    const chatId = parsePositiveInt(msg.chat?.id);
    const isPrivate = msg.chat?.type === 'private';
    const isBot = msg.from?.is_bot === true;

    const startMatch = /^\/start(?:@[A-Za-z0-9_]+)?\s+pair_([0-9a-f]{32})(?:\s|$)/.exec(
      msg.text.trim(),
    );

    if (fromId && chatId && isPrivate && !isBot && startMatch) {
      const nonce = startMatch[1];
      if (!NONCE_RE.test(nonce)) {
        return jsonResponse({ ok: true });
      }

      const batchRes = await env.DB.batch([
        env.DB.prepare(
          `DELETE FROM pair_sessions WHERE from_id = ? AND state = 'pending'`,
        ).bind(fromId),
        env.DB.prepare(
          `UPDATE pair_sessions
           SET from_id = ?, state = 'pending'
           WHERE nonce = ? AND from_id IS NULL AND state = 'awaiting_start' AND expires_at > ?`,
        ).bind(fromId, nonce, now),
      ]);

      if ((batchRes[1]?.meta?.changes ?? 0) !== 1) {
        await sendPlainMessage(
          env.MANAGER_BOT_TOKEN,
          chatId,
          'انتهت صلاحية جلسة الربط أو غير صالحة. أنشئ رمز QR جديداً من HaramLite ثم أعد المحاولة.',
          true,
          fetchFn,
        ).catch(() => {});
        return jsonResponse({ ok: true });
      }

      await sendManagedBotRequest(
        env.MANAGER_BOT_TOKEN,
        chatId,
        requestIdFromNonce(nonce),
        fetchFn,
      );
      return jsonResponse({ ok: true });
    }

    return jsonResponse({ ok: true });
  }

  // Case 2: Update.managed_bot (creation, token update, or owner update)
  if (body.managed_bot) {
    const ownerUserId = parsePositiveInt(body.managed_bot.user?.id);
    const botUserId = parsePositiveInt(body.managed_bot.bot?.id);
    if (!ownerUserId || !botUserId) {
      return jsonResponse({ ok: true });
    }

    const pending = await env.DB.prepare(
      `SELECT nonce FROM pair_sessions
       WHERE from_id = ? AND state = 'pending' AND expires_at > ?
       LIMIT 1`,
    )
      .bind(ownerUserId, now)
      .first<{ nonce: string }>();

    // Ignore managed_bot updates caused by later token rotations or non-pairing events
    if (!pending) {
      return jsonResponse({ ok: true });
    }

    const botToken = await getManagedBotToken(env.MANAGER_BOT_TOKEN, botUserId, fetchFn);
    const rotateToken = randomBase64Url(32);
    const rotateHash = await sha256Hex(rotateToken);
    const deliveryExpiresAt = now + DELIVERY_TTL_SECS;

    const encryptedPayload = await encryptPayload(
      env.PAYLOAD_ENC_KEY,
      JSON.stringify({
        bot_token: botToken,
        bot_user_id: botUserId,
        owner_user_id: ownerUserId,
        rotate_token: rotateToken,
      }),
      pairAad(pending.nonce),
    );

    const batchRes = await env.DB.batch([
      env.DB.prepare(
        `UPDATE pair_sessions
         SET state = 'delivered', encrypted_payload = ?, delivery_expires_at = ?
         WHERE nonce = ? AND state = 'pending' AND expires_at > ?`,
      ).bind(encryptedPayload, deliveryExpiresAt, pending.nonce, now),
      env.DB.prepare(
        `INSERT INTO managed_bots (
           bot_user_id, owner_user_id, rotate_token_hash, next_rotate_token_hash,
           state, in_flight_until, last_attempt_at, last_success_at,
           encrypted_payload, delivery_expires_at
         ) VALUES (?, ?, ?, NULL, 'idle', NULL, 0, ?, NULL, NULL)
         ON CONFLICT(bot_user_id) DO UPDATE SET
           rotate_token_hash = excluded.rotate_token_hash,
           next_rotate_token_hash = NULL,
           state = 'idle',
           in_flight_until = NULL,
           last_success_at = excluded.last_success_at,
           encrypted_payload = NULL,
           delivery_expires_at = NULL
         WHERE managed_bots.owner_user_id = excluded.owner_user_id`,
      ).bind(botUserId, ownerUserId, rotateHash, now),
    ]);

    const pairUpdated = (batchRes[0]?.meta?.changes ?? 0) === 1;
    const botUpserted = (batchRes[1]?.meta?.changes ?? 0) === 1;

    if (!pairUpdated || !botUpserted) {
      await env.DB.prepare(`DELETE FROM pair_sessions WHERE nonce = ?`)
        .bind(pending.nonce)
        .run();
      await sendPlainMessage(
        env.MANAGER_BOT_TOKEN,
        ownerUserId,
        'تعذر إتمام ربط البوت. تأكد من أن الجلسة لم تنتهِ وأن البوت غير مملوك لحساب آخر.',
        true,
        fetchFn,
      ).catch(() => {});
      return jsonResponse({ ok: true });
    }

    await sendPlainMessage(
      env.MANAGER_BOT_TOKEN,
      ownerUserId,
      'تم ربط البوت بنجاح! يمكنك العودة إلى تطبيق HaramLite الآن.',
      true,
      fetchFn,
    ).catch(() => {});
    return jsonResponse({ ok: true });
  }

  return jsonResponse({ ok: true });
}

async function handlePairPoll(req: Request, env: Env, now: number): Promise<Response> {
  const rl = await env.RL_POLL.limit({ key: getClientIp(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, { 'Retry-After': '60' });
  }

  const secret = parseBearer(req);
  if (!secret) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const body = await readJsonObject(req);
  const nonce = typeof body?.nonce === 'string' ? body.nonce : '';
  if (!NONCE_RE.test(nonce)) {
    return jsonResponse({ error: 'invalid_nonce' }, 400);
  }

  // Strictly read-only D1 SELECT (zero D1 writes in poll)
  const row = await env.DB.prepare(
    `SELECT nonce, secret_hash, from_id, state, encrypted_payload, expires_at, delivery_expires_at
     FROM pair_sessions WHERE nonce = ?`,
  )
    .bind(nonce)
    .first<PairSessionRow>();

  if (!row) {
    return jsonResponse({ error: 'not_found' }, 404);
  }

  const secretHash = await sha256Hex(secret);
  if (!(await constantTimeEqual(secretHash, row.secret_hash))) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  if (row.state === 'delivered') {
    if (
      row.delivery_expires_at !== null &&
      row.delivery_expires_at > now &&
      row.encrypted_payload
    ) {
      const plaintext = await decryptPayload(
        env.PAYLOAD_ENC_KEY,
        row.encrypted_payload,
        pairAad(nonce),
      );
      const payload = JSON.parse(plaintext) as Record<string, unknown>;
      return jsonResponse({
        status: 'delivered',
        bot_token: payload.bot_token,
        bot_user_id: payload.bot_user_id,
        owner_user_id: payload.owner_user_id,
        rotate_token: payload.rotate_token,
      });
    }
    return jsonResponse({ status: 'expired' }, 410);
  }

  if (row.expires_at <= now) {
    return jsonResponse({ status: 'expired' }, 410);
  }

  return jsonResponse({ status: row.state });
}

async function handlePairAck(req: Request, env: Env): Promise<Response> {
  const secret = parseBearer(req);
  if (!secret) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const body = await readJsonObject(req);
  const nonce = typeof body?.nonce === 'string' ? body.nonce : '';
  if (!NONCE_RE.test(nonce)) {
    return jsonResponse({ error: 'invalid_nonce' }, 400);
  }

  const secretHash = await sha256Hex(secret);
  await env.DB.prepare(`DELETE FROM pair_sessions WHERE nonce = ? AND secret_hash = ?`)
    .bind(nonce, secretHash)
    .run();

  return jsonResponse({ ok: true });
}

async function handleTokenReplace(
  req: Request,
  env: Env,
  now: number,
  fetchFn: FetchFn,
): Promise<Response> {
  const rl = await env.RL_REPLACE.limit({ key: getClientIp(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, { 'Retry-After': '60' });
  }

  const token = parseBearer(req);
  if (!token) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const body = await readJsonObject(req);
  const botUserId = parsePositiveInt(body?.bot_user_id);
  if (!botUserId) {
    return jsonResponse({ error: 'invalid_bot_user_id' }, 400);
  }

  const row = await env.DB.prepare(
    `SELECT bot_user_id, owner_user_id, rotate_token_hash, next_rotate_token_hash,
            state, in_flight_until, last_attempt_at, last_success_at,
            encrypted_payload, delivery_expires_at
     FROM managed_bots WHERE bot_user_id = ?`,
  )
    .bind(botUserId)
    .first<ManagedBotRow>();

  if (!row) {
    return jsonResponse({ error: 'not_found' }, 404);
  }

  const tokenHash = await sha256Hex(token);

  // Step 1: Constant-time Dual-Slot auth
  const matchedCurrent = await constantTimeEqual(tokenHash, row.rotate_token_hash);
  const matchedNext =
    row.next_rotate_token_hash !== null &&
    (await constantTimeEqual(tokenHash, row.next_rotate_token_hash));

  if (!matchedCurrent && !matchedNext) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  // Step 2: Idempotent redelivery if matchedCurrent within active delivery window (0 D1 writes)
  if (
    matchedCurrent &&
    row.state === 'delivered' &&
    row.delivery_expires_at !== null &&
    row.delivery_expires_at > now &&
    row.encrypted_payload
  ) {
    const plaintext = await decryptPayload(
      env.PAYLOAD_ENC_KEY,
      row.encrypted_payload,
      botAad(botUserId),
    );
    const payload = JSON.parse(plaintext) as Record<string, unknown>;
    return jsonResponse({
      bot_token: payload.bot_token,
      rotate_token: payload.rotate_token,
    });
  }

  // Step 3: If matchedNext, client proved it saved the previous rotation even though ack dropped.
  // Implicitly promote next_rotate_token_hash BEFORE lease acquisition so delivery_expires_at cannot block.
  if (matchedNext) {
    await env.DB.prepare(
      `UPDATE managed_bots
       SET rotate_token_hash = next_rotate_token_hash,
           next_rotate_token_hash = NULL,
           encrypted_payload = NULL,
           delivery_expires_at = NULL,
           state = 'idle',
           in_flight_until = NULL
       WHERE bot_user_id = ? AND next_rotate_token_hash = ?`,
    )
      .bind(botUserId, row.next_rotate_token_hash)
      .run();
  }

  const cooldownSecs = parsePositiveConfigInt(env.ROTATE_COOLDOWN_SECS, DEFAULT_COOLDOWN_SECS);
  const leaseSecs = parsePositiveConfigInt(env.ROTATE_LEASE_SECS, DEFAULT_LEASE_SECS);
  const inFlightUntil = now + leaseSecs;
  const minLastAttempt = now - cooldownSecs;

  // Step 4: Atomic timed lease + cooldown acquisition (clears any stale next_rotate_token_hash)
  const leaseRes = await env.DB.prepare(
    `UPDATE managed_bots
     SET state = 'in_flight',
         in_flight_until = ?,
         last_attempt_at = ?,
         next_rotate_token_hash = NULL,
         encrypted_payload = NULL,
         delivery_expires_at = NULL
     WHERE bot_user_id = ?
       AND (
         (state = 'idle' AND last_attempt_at <= ?)
         OR (state = 'in_flight' AND in_flight_until < ?)
         OR (state = 'delivered'
             AND (delivery_expires_at IS NULL OR delivery_expires_at <= ?)
             AND last_attempt_at <= ?)
       )`,
  )
    .bind(inFlightUntil, now, botUserId, minLastAttempt, now, now, minLastAttempt)
    .run();

  // Step 5: Differentiate 409 Conflict (active in_flight lease) vs 429 Too Many Requests (cooldown)
  if ((leaseRes.meta?.changes ?? 0) !== 1) {
    const latest = await env.DB.prepare(
      `SELECT state, in_flight_until, last_attempt_at FROM managed_bots WHERE bot_user_id = ?`,
    )
      .bind(botUserId)
      .first<Pick<ManagedBotRow, 'state' | 'in_flight_until' | 'last_attempt_at'>>();

    if (
      latest &&
      latest.state === 'in_flight' &&
      latest.in_flight_until !== null &&
      latest.in_flight_until >= now
    ) {
      const retryAfter = Math.max(1, latest.in_flight_until - now);
      return jsonResponse(
        { error: 'rotation_in_flight', retry_after: retryAfter },
        409,
        { 'Retry-After': String(retryAfter) },
      );
    }

    const retryAfter = latest
      ? Math.max(1, latest.last_attempt_at + cooldownSecs - now)
      : cooldownSecs;
    return jsonResponse(
      { error: 'cooldown_active', retry_after: retryAfter },
      429,
      { 'Retry-After': String(retryAfter) },
    );
  }

  let newBotToken: string;
  try {
    newBotToken = await replaceManagedBotToken(env.MANAGER_BOT_TOKEN, botUserId, fetchFn);
  } catch {
    await env.DB.prepare(
      `UPDATE managed_bots
       SET state = 'idle', in_flight_until = NULL
       WHERE bot_user_id = ? AND state = 'in_flight' AND in_flight_until = ?`,
    )
      .bind(botUserId, inFlightUntil)
      .run();
    return jsonResponse({ error: 'telegram_upstream_failed' }, 502);
  }

  const newRotateToken = randomBase64Url(32);
  const newRotateHash = await sha256Hex(newRotateToken);
  const deliveryExpiresAt = now + DELIVERY_TTL_SECS;
  const encryptedPayload = await encryptPayload(
    env.PAYLOAD_ENC_KEY,
    JSON.stringify({
      bot_token: newBotToken,
      rotate_token: newRotateToken,
    }),
    botAad(botUserId),
  );

  // Save encrypted payload + next_rotate_token_hash BEFORE returning, keeping rotate_token_hash intact
  await env.DB.prepare(
    `UPDATE managed_bots
     SET next_rotate_token_hash = ?,
         encrypted_payload = ?,
         delivery_expires_at = ?,
         state = 'delivered',
         in_flight_until = NULL,
         last_success_at = ?
     WHERE bot_user_id = ?`,
  )
    .bind(newRotateHash, encryptedPayload, deliveryExpiresAt, now, botUserId)
    .run();

  return jsonResponse({
    bot_token: newBotToken,
    rotate_token: newRotateToken,
  });
}

async function handleTokenAck(req: Request, env: Env): Promise<Response> {
  const token = parseBearer(req);
  if (!token) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const body = await readJsonObject(req);
  const botUserId = parsePositiveInt(body?.bot_user_id);
  if (!botUserId) {
    return jsonResponse({ error: 'invalid_bot_user_id' }, 400);
  }

  const hash = await sha256Hex(token);

  const res = await env.DB.prepare(
    `UPDATE managed_bots
     SET rotate_token_hash = next_rotate_token_hash,
         next_rotate_token_hash = NULL,
         encrypted_payload = NULL,
         delivery_expires_at = NULL,
         state = 'idle',
         in_flight_until = NULL
     WHERE bot_user_id = ? AND next_rotate_token_hash = ?`,
  )
    .bind(botUserId, hash)
    .run();

  if ((res.meta?.changes ?? 0) === 1) {
    return jsonResponse({ ok: true });
  }

  const existing = await env.DB.prepare(
    `SELECT rotate_token_hash FROM managed_bots WHERE bot_user_id = ?`,
  )
    .bind(botUserId)
    .first<{ rotate_token_hash: string }>();

  if (!existing) {
    return jsonResponse({ error: 'not_found' }, 404);
  }

  if (await constantTimeEqual(hash, existing.rotate_token_hash)) {
    return jsonResponse({ ok: true });
  }

  return jsonResponse({ error: 'unauthorized' }, 401);
}

/** Periodic D1 cleanup: NEVER clears next_rotate_token_hash and NEVER calls Telegram. */
export async function runCleanup(env: Env, now: number): Promise<void> {
  await env.DB.batch([
    env.DB.prepare(
      `DELETE FROM pair_sessions
       WHERE (state != 'delivered' AND expires_at <= ?)
          OR (state = 'delivered' AND delivery_expires_at IS NOT NULL AND delivery_expires_at <= ?)`,
    ).bind(now, now),
    env.DB.prepare(
      `UPDATE managed_bots
       SET state = 'idle',
           encrypted_payload = NULL,
           delivery_expires_at = NULL,
           in_flight_until = NULL
       WHERE state = 'delivered'
         AND delivery_expires_at IS NOT NULL
         AND delivery_expires_at <= ?`,
    ).bind(now),
    env.DB.prepare(
      `UPDATE managed_bots
       SET state = 'idle',
           in_flight_until = NULL
       WHERE state = 'in_flight'
         AND in_flight_until IS NOT NULL
         AND in_flight_until <= ?`,
    ).bind(now),
  ]);
}

export function createWorkerHandler(deps: WorkerDeps = {}) {
  const nowSec = deps.nowSec ?? (() => Math.floor(Date.now() / 1000));
  const fetchFn = deps.fetchFn ?? fetch;

  return {
    async fetch(req: Request, env: Env): Promise<Response> {
      try {
        const url = new URL(req.url);
        const now = nowSec();

        if (url.pathname === '/tg/health') {
          if (req.method !== 'GET') {
            return jsonResponse({ error: 'method_not_allowed' }, 405);
          }
          return jsonResponse({ ok: true });
        }

        if (req.method !== 'POST') {
          return jsonResponse({ error: 'method_not_allowed' }, 405);
        }

        switch (url.pathname) {
          case '/tg/pair/start':
            return await handlePairStart(req, env, now);
          case '/tg/webhook':
            return await handleWebhook(req, env, now, fetchFn);
          case '/tg/pair/poll':
            return await handlePairPoll(req, env, now);
          case '/tg/pair/ack':
            return await handlePairAck(req, env);
          case '/tg/token/replace':
            return await handleTokenReplace(req, env, now, fetchFn);
          case '/tg/token/ack':
            return await handleTokenAck(req, env);
          default:
            return jsonResponse({ error: 'not_found' }, 404);
        }
      } catch {
        return jsonResponse({ error: 'internal_error' }, 500);
      }
    },

    async scheduled(
      _controller: ScheduledController,
      env: Env,
      ctx: ExecutionContext,
    ): Promise<void> {
      ctx.waitUntil(runCleanup(env, nowSec()));
    },
  };
}

export default createWorkerHandler();
