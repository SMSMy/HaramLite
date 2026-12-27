import {
  constantTimeEqual,
  decryptPayload,
  encryptPayload,
  randomBase64Url,
  sha256Hex,
} from '../crypto';
import type { ManagedBotRow } from '../db';
import {
  CLIENT_MAX_BODY_BYTES,
  DEFAULT_COOLDOWN_SECS,
  DEFAULT_LEASE_SECS,
  DELIVERY_TTL_SECS,
  type Env,
  botAad,
  bodyErrorResponse,
  getClientIpKey,
  jsonResponse,
  logServerError,
  parseBearer,
  parsePositiveConfigInt,
  parsePositiveInt,
  readJsonObject,
} from '../http';
import {
  type FetchFn,
  TelegramApiError,
  type TelegramCallOptions,
  replaceManagedBotToken,
} from '../telegram';

export async function handleTokenReplace(
  req: Request,
  env: Env,
  nowSec: () => number,
  fetchFn: FetchFn,
  telegramOpts?: TelegramCallOptions,
): Promise<Response> {
  const ipRl = await env.RL_REPLACE.limit({ key: getClientIpKey(req) });
  if (!ipRl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, {
      'Retry-After': '60',
    });
  }

  const token = parseBearer(req);
  if (!token) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const parsed = await readJsonObject(req, CLIENT_MAX_BODY_BYTES);
  if (!parsed.ok) {
    return bodyErrorResponse(parsed.status);
  }

  const botUserId = parsePositiveInt(parsed.data.bot_user_id);
  if (!botUserId) {
    return jsonResponse({ error: 'invalid_bot_user_id' }, 400);
  }

  const botRl = await env.RL_REPLACE.limit({ key: `bot:${botUserId}` });
  if (!botRl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, {
      'Retry-After': '60',
    });
  }

  const now = nowSec();
  const row = await env.DB.prepare(
    `SELECT bot_user_id, owner_user_id, rotate_token_hash, next_rotate_token_hash,
            state, in_flight_until, lease_id, last_attempt_at, last_success_at,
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
           in_flight_until = NULL,
           lease_id = NULL
       WHERE bot_user_id = ? AND next_rotate_token_hash = ?`,
    )
      .bind(botUserId, row.next_rotate_token_hash)
      .run();
  }

  const expectedCurrentHash = matchedNext
    ? row.next_rotate_token_hash!
    : row.rotate_token_hash;
  const leaseId = randomBase64Url(16);

  const cooldownSecs = parsePositiveConfigInt(env.ROTATE_COOLDOWN_SECS, DEFAULT_COOLDOWN_SECS);
  const leaseSecs = parsePositiveConfigInt(env.ROTATE_LEASE_SECS, DEFAULT_LEASE_SECS);
  const inFlightUntil = now + leaseSecs;
  const minLastAttempt = now - cooldownSecs;

  // Step 4: Atomic timed lease + cooldown acquisition conditioned on expectedCurrentHash.
  // Keeps next_rotate_token_hash intact until replaceManagedBotToken succeeds so a 502 cannot lose it.
  const leaseRes = await env.DB.prepare(
    `UPDATE managed_bots
     SET state = 'in_flight',
         in_flight_until = ?,
         lease_id = ?,
         last_attempt_at = ?,
         encrypted_payload = NULL,
         delivery_expires_at = NULL
     WHERE bot_user_id = ?
       AND rotate_token_hash = ?
       AND (
         (state = 'idle' AND last_attempt_at <= ?)
         OR (state = 'in_flight' AND (in_flight_until IS NULL OR in_flight_until <= ?))
         OR (state = 'delivered'
             AND (delivery_expires_at IS NULL OR delivery_expires_at <= ?)
             AND last_attempt_at <= ?)
       )`,
  )
    .bind(
      inFlightUntil,
      leaseId,
      now,
      botUserId,
      expectedCurrentHash,
      minLastAttempt,
      now,
      now,
      minLastAttempt,
    )
    .run();

  // Step 5: Re-read on CAS miss -> 401 on hash rotation, 200 idempotent redelivery, 409 in_flight, or 429 cooldown
  if ((leaseRes.meta?.changes ?? 0) !== 1) {
    const latest = await env.DB.prepare(
      `SELECT rotate_token_hash, state, in_flight_until, last_attempt_at,
              encrypted_payload, delivery_expires_at
       FROM managed_bots WHERE bot_user_id = ?`,
    )
      .bind(botUserId)
      .first<
        Pick<
          ManagedBotRow,
          | 'rotate_token_hash'
          | 'state'
          | 'in_flight_until'
          | 'last_attempt_at'
          | 'encrypted_payload'
          | 'delivery_expires_at'
        >
      >();

    if (!latest || !(await constantTimeEqual(latest.rotate_token_hash, expectedCurrentHash))) {
      return jsonResponse({ error: 'unauthorized' }, 401);
    }

    if (
      latest.state === 'delivered' &&
      latest.delivery_expires_at !== null &&
      latest.delivery_expires_at > now &&
      latest.encrypted_payload
    ) {
      const plaintext = await decryptPayload(
        env.PAYLOAD_ENC_KEY,
        latest.encrypted_payload,
        botAad(botUserId),
      );
      const payload = JSON.parse(plaintext) as Record<string, unknown>;
      return jsonResponse({
        bot_token: payload.bot_token,
        rotate_token: payload.rotate_token,
      });
    }

    if (
      latest.state === 'in_flight' &&
      latest.in_flight_until !== null &&
      latest.in_flight_until > now
    ) {
      const retryAfter = Math.max(1, latest.in_flight_until - now);
      return jsonResponse(
        { error: 'rotation_in_flight', retry_after: retryAfter },
        409,
        { 'Retry-After': String(retryAfter) },
      );
    }

    const retryAfter = Math.max(1, latest.last_attempt_at + cooldownSecs - now);
    return jsonResponse(
      { error: 'cooldown_active', retry_after: retryAfter },
      429,
      { 'Retry-After': String(retryAfter) },
    );
  }

  let newBotToken: string;
  try {
    newBotToken = await replaceManagedBotToken(
      env.MANAGER_BOT_TOKEN,
      botUserId,
      fetchFn,
      telegramOpts,
    );
  } catch (err) {
    await env.DB.prepare(
      `UPDATE managed_bots
       SET state = 'idle', in_flight_until = NULL, lease_id = NULL
       WHERE bot_user_id = ? AND state = 'in_flight' AND lease_id = ?`,
    )
      .bind(botUserId, leaseId)
      .run();
    logServerError('replace_managed_bot_token_failed', {
      bot_user_id: botUserId,
      upstream_status: err instanceof TelegramApiError ? err.status : 502,
    });
    return jsonResponse({ error: 'telegram_upstream_failed' }, 502);
  }

  const commitNow = nowSec();
  const newRotateToken = randomBase64Url(32);
  const newRotateHash = await sha256Hex(newRotateToken);
  const deliveryExpiresAt = commitNow + DELIVERY_TTL_SECS;
  const encryptedPayload = await encryptPayload(
    env.PAYLOAD_ENC_KEY,
    JSON.stringify({
      bot_token: newBotToken,
      rotate_token: newRotateToken,
    }),
    botAad(botUserId),
  );

  // Save encrypted payload + next_rotate_token_hash BEFORE returning, gated by unique lease_id + expectedCurrentHash
  const commitRes = await env.DB.prepare(
    `UPDATE managed_bots
     SET next_rotate_token_hash = ?,
         encrypted_payload = ?,
         delivery_expires_at = ?,
         state = 'delivered',
         in_flight_until = NULL,
         lease_id = NULL,
         last_success_at = ?
     WHERE bot_user_id = ?
       AND state = 'in_flight'
       AND lease_id = ?
       AND rotate_token_hash = ?`,
  )
    .bind(
      newRotateHash,
      encryptedPayload,
      deliveryExpiresAt,
      commitNow,
      botUserId,
      leaseId,
      expectedCurrentHash,
    )
    .run();

  if ((commitRes.meta?.changes ?? 0) !== 1) {
    return jsonResponse({ error: 'rotation_conflict' }, 409);
  }

  return jsonResponse({
    bot_token: newBotToken,
    rotate_token: newRotateToken,
  });
}

export async function handleTokenAck(req: Request, env: Env): Promise<Response> {
  const rl = await env.RL_ACK.limit({ key: getClientIpKey(req) });
  if (!rl.success) {
    return jsonResponse({ error: 'rate_limited' }, 429, {
      'Retry-After': '60',
    });
  }

  const token = parseBearer(req);
  if (!token) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const parsed = await readJsonObject(req, CLIENT_MAX_BODY_BYTES);
  if (!parsed.ok) {
    return bodyErrorResponse(parsed.status);
  }

  const botUserId = parsePositiveInt(parsed.data.bot_user_id);
  if (!botUserId) {
    return jsonResponse({ error: 'invalid_bot_user_id' }, 400);
  }

  const hash = await sha256Hex(token);

  // SELECT + constant-time auth FIRST -> zero D1 writes on unauthenticated requests & uniform 401
  const existing = await env.DB.prepare(
    `SELECT rotate_token_hash, next_rotate_token_hash
     FROM managed_bots WHERE bot_user_id = ?`,
  )
    .bind(botUserId)
    .first<Pick<ManagedBotRow, 'rotate_token_hash' | 'next_rotate_token_hash'>>();

  if (!existing) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const matchedNext =
    existing.next_rotate_token_hash !== null &&
    (await constantTimeEqual(hash, existing.next_rotate_token_hash));
  const matchedCurrent = await constantTimeEqual(hash, existing.rotate_token_hash);

  if (!matchedNext && !matchedCurrent) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  if (matchedNext) {
    const res = await env.DB.prepare(
      `UPDATE managed_bots
       SET rotate_token_hash = next_rotate_token_hash,
           next_rotate_token_hash = NULL,
           encrypted_payload = NULL,
           delivery_expires_at = NULL,
           state = 'idle',
           in_flight_until = NULL,
           lease_id = NULL
       WHERE bot_user_id = ? AND next_rotate_token_hash = ?`,
    )
      .bind(botUserId, existing.next_rotate_token_hash)
      .run();

    if ((res.meta?.changes ?? 0) !== 1) {
      const latest = await env.DB.prepare(
        `SELECT rotate_token_hash FROM managed_bots WHERE bot_user_id = ?`,
      )
        .bind(botUserId)
        .first<Pick<ManagedBotRow, 'rotate_token_hash'>>();

      if (!latest || !(await constantTimeEqual(hash, latest.rotate_token_hash))) {
        return jsonResponse({ error: 'unauthorized' }, 401);
      }
    }
  }

  return jsonResponse({ ok: true });
}
