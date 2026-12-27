import {
  constantTimeEqual,
  decryptPayload,
  randomBase64Url,
  randomHex,
  sha256Hex,
} from '../crypto';
import type { PairSessionRow } from '../db';
import {
  CLIENT_MAX_BODY_BYTES,
  type Env,
  NONCE_RE,
  SESSION_TTL_SECS,
  bodyErrorResponse,
  getClientIpKey,
  jsonResponse,
  logServerError,
  pairAad,
  parseBearer,
  readJsonObject,
} from '../http';

export async function handlePairStart(
  req: Request,
  env: Env,
  now: number,
): Promise<Response> {
  const rl = await env.RL_START.limit({ key: getClientIpKey(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, {
      'Retry-After': '60',
    });
  }

  const botUsername = (env.MANAGER_BOT_USERNAME ?? '')
    .trim()
    .replace(/^@+/, '');
  const encKey = (env.PAYLOAD_ENC_KEY ?? '').trim();
  if (!botUsername || !encKey) {
    logServerError('pair_start_misconfigured', {
      missing_manager_bot_username: !botUsername,
      missing_payload_enc_key: !encKey,
    });
    return jsonResponse({ error: 'service_unavailable' }, 503);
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

  return jsonResponse({
    nonce,
    secret,
    qr_url: `https://t.me/${botUsername}?start=pair_${nonce}`,
    expires_in: SESSION_TTL_SECS,
  });
}

export async function handlePairPoll(
  req: Request,
  env: Env,
  now: number,
): Promise<Response> {
  const rl = await env.RL_POLL.limit({ key: getClientIpKey(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, {
      'Retry-After': '60',
    });
  }

  const secret = parseBearer(req);
  if (!secret) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const parsed = await readJsonObject(req, CLIENT_MAX_BODY_BYTES);
  if (!parsed.ok) {
    return bodyErrorResponse(parsed.status);
  }

  const nonce = typeof parsed.data.nonce === 'string' ? parsed.data.nonce : '';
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

export async function handlePairAck(
  req: Request,
  env: Env,
): Promise<Response> {
  const rl = await env.RL_ACK.limit({ key: getClientIpKey(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, {
      'Retry-After': '60',
    });
  }

  const secret = parseBearer(req);
  if (!secret) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const parsed = await readJsonObject(req, CLIENT_MAX_BODY_BYTES);
  if (!parsed.ok) {
    return bodyErrorResponse(parsed.status);
  }

  const nonce = typeof parsed.data.nonce === 'string' ? parsed.data.nonce : '';
  if (!NONCE_RE.test(nonce)) {
    return jsonResponse({ error: 'invalid_nonce' }, 400);
  }

  // SELECT + constant-time secret verification BEFORE any DELETE
  const row = await env.DB.prepare(
    `SELECT secret_hash FROM pair_sessions WHERE nonce = ?`,
  )
    .bind(nonce)
    .first<Pick<PairSessionRow, 'secret_hash'>>();

  if (!row) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const secretHash = await sha256Hex(secret);
  if (!(await constantTimeEqual(secretHash, row.secret_hash))) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  await env.DB.prepare(
    `DELETE FROM pair_sessions WHERE nonce = ? AND secret_hash = ?`,
  )
    .bind(nonce, row.secret_hash)
    .run();

  return jsonResponse({ ok: true });
}
