import {
  constantTimeEqual,
  encryptPayload,
  randomBase64Url,
  sha256Hex,
} from '../crypto';
import type { ManagedBotRow, PairSessionRow } from '../db';
import {
  DELIVERY_TTL_SECS,
  type Env,
  MAX_WEBHOOK_SECRET_LEN,
  NONCE_RE,
  type TelegramUpdate,
  WEBHOOK_MAX_BODY_BYTES,
  bodyErrorResponse,
  jsonResponse,
  logServerError,
  pairAad,
  parsePositiveInt,
  readJsonObject,
  requestIdFromNonce,
} from '../http';
import {
  type FetchFn,
  TelegramApiError,
  type TelegramCallOptions,
  getManagedBotToken,
  sendManagedBotRequest,
  sendPlainMessage,
} from '../telegram';

export async function handleWebhook(
  req: Request,
  env: Env,
  nowSec: () => number,
  fetchFn: FetchFn,
  telegramOpts?: TelegramCallOptions,
): Promise<Response> {
  const providedSecret = req.headers.get('X-Telegram-Bot-Api-Secret-Token') ?? '';
  if (
    !env.WEBHOOK_SECRET ||
    providedSecret.length > MAX_WEBHOOK_SECRET_LEN ||
    !(await constantTimeEqual(providedSecret, env.WEBHOOK_SECRET))
  ) {
    return jsonResponse({ error: 'unauthorized' }, 401);
  }

  const parsed = await readJsonObject(req, WEBHOOK_MAX_BODY_BYTES);
  if (!parsed.ok) {
    return bodyErrorResponse(parsed.status);
  }
  const body = parsed.data as TelegramUpdate;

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

      const now = nowSec();
      const session = await env.DB.prepare(
        `SELECT nonce, from_id, state, expires_at
         FROM pair_sessions WHERE nonce = ?`,
      )
        .bind(nonce)
        .first<Pick<PairSessionRow, 'nonce' | 'from_id' | 'state' | 'expires_at'>>();

      if (!session || session.expires_at <= now) {
        await sendPlainMessage(
          env.MANAGER_BOT_TOKEN,
          chatId,
          'انتهت صلاحية جلسة الربط أو غير صالحة. أنشئ رمز QR جديداً من HaramLite ثم أعد المحاولة.',
          true,
          fetchFn,
          telegramOpts,
        ).catch(() => {});
        return jsonResponse({ ok: true });
      }

      const alreadyOwnedPending =
        session.state === 'pending' && session.from_id === fromId;

      if (!alreadyOwnedPending) {
        if (session.state !== 'awaiting_start' || session.from_id !== null) {
          await sendPlainMessage(
            env.MANAGER_BOT_TOKEN,
            chatId,
            'انتهت صلاحية جلسة الربط أو غير صالحة. أنشئ رمز QR جديداً من HaramLite ثم أعد المحاولة.',
            true,
            fetchFn,
            telegramOpts,
          ).catch(() => {});
          return jsonResponse({ ok: true });
        }

        // Only clear older pending sessions for this user when the new awaiting_start nonce is still valid
        const batchRes = await env.DB.batch([
          env.DB.prepare(
            `DELETE FROM pair_sessions
             WHERE from_id = ?
               AND state = 'pending'
               AND nonce != ?
               AND EXISTS (
                 SELECT 1 FROM pair_sessions
                 WHERE nonce = ? AND from_id IS NULL AND state = 'awaiting_start' AND expires_at > ?
               )`,
          ).bind(fromId, nonce, nonce, now),
          env.DB.prepare(
            `UPDATE pair_sessions
             SET from_id = ?, state = 'pending'
             WHERE nonce = ? AND from_id IS NULL AND state = 'awaiting_start' AND expires_at > ?`,
          ).bind(fromId, nonce, now),
        ]);

        if ((batchRes[1]?.meta?.changes ?? 0) !== 1) {
          const recheck = await env.DB.prepare(
            `SELECT from_id, state, expires_at FROM pair_sessions WHERE nonce = ?`,
          )
            .bind(nonce)
            .first<Pick<PairSessionRow, 'from_id' | 'state' | 'expires_at'>>();

          const isConcurrentSameUser =
            recheck !== null &&
            recheck.state === 'pending' &&
            recheck.from_id === fromId &&
            recheck.expires_at > nowSec();

          if (!isConcurrentSameUser) {
            await sendPlainMessage(
              env.MANAGER_BOT_TOKEN,
              chatId,
              'انتهت صلاحية جلسة الربط أو غير صالحة. أنشئ رمز QR جديداً من HaramLite ثم أعد المحاولة.',
              true,
              fetchFn,
              telegramOpts,
            ).catch(() => {});
            return jsonResponse({ ok: true });
          }
        }
      }

      try {
        await sendManagedBotRequest(
          env.MANAGER_BOT_TOKEN,
          chatId,
          requestIdFromNonce(nonce),
          fetchFn,
          telegramOpts,
        );
      } catch (err) {
        if (err instanceof TelegramApiError && err.status >= 400 && err.status < 500) {
          return jsonResponse({ ok: true });
        }
        logServerError('webhook_send_managed_bot_request_failed', {
          upstream_status: err instanceof TelegramApiError ? err.status : 502,
        });
        return jsonResponse({ error: 'telegram_upstream_failed' }, 500);
      }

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

    const now = nowSec();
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

    // Check existing ownership & active rotation BEFORE calling getManagedBotToken
    const existingBot = await env.DB.prepare(
      `SELECT owner_user_id, state, in_flight_until, delivery_expires_at
       FROM managed_bots WHERE bot_user_id = ?`,
    )
      .bind(botUserId)
      .first<
        Pick<
          ManagedBotRow,
          'owner_user_id' | 'state' | 'in_flight_until' | 'delivery_expires_at'
        >
      >();

    if (existingBot) {
      if (existingBot.owner_user_id !== ownerUserId) {
        await env.DB.prepare(
          `DELETE FROM pair_sessions WHERE nonce = ? AND from_id = ? AND state = 'pending'`,
        )
          .bind(pending.nonce, ownerUserId)
          .run();
        await sendPlainMessage(
          env.MANAGER_BOT_TOKEN,
          ownerUserId,
          'تعذر إتمام ربط البوت. تأكد من أن الجلسة لم تنتهِ وأن البوت غير مملوك لحساب آخر.',
          true,
          fetchFn,
          telegramOpts,
        ).catch(() => {});
        return jsonResponse({ ok: true });
      }

      const activeRotation =
        (existingBot.state === 'in_flight' &&
          existingBot.in_flight_until !== null &&
          existingBot.in_flight_until > now) ||
        (existingBot.state === 'delivered' &&
          existingBot.delivery_expires_at !== null &&
          existingBot.delivery_expires_at > now);

      if (activeRotation) {
        // Ignore Update.managed_bot side-effect from an active rotation of another/same bot
        return jsonResponse({ ok: true });
      }
    }

    let botToken: string;
    try {
      botToken = await getManagedBotToken(
        env.MANAGER_BOT_TOKEN,
        botUserId,
        fetchFn,
        telegramOpts,
      );
    } catch (err) {
      if (err instanceof TelegramApiError && err.status >= 400 && err.status < 500) {
        return jsonResponse({ ok: true });
      }
      logServerError('webhook_get_managed_bot_token_failed', {
        bot_user_id: botUserId,
        upstream_status: err instanceof TelegramApiError ? err.status : 502,
      });
      return jsonResponse({ error: 'telegram_upstream_failed' }, 500);
    }

    const commitNow = nowSec();
    const rotateToken = randomBase64Url(32);
    const rotateHash = await sha256Hex(rotateToken);
    const deliveryExpiresAt = commitNow + DELIVERY_TTL_SECS;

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

    // Mandatory order: (1) prove pending session & upsert managed_bots, then (2) mark pair_sessions delivered
    const batchRes = await env.DB.batch([
      env.DB.prepare(
        `INSERT INTO managed_bots (
           bot_user_id, owner_user_id, rotate_token_hash, next_rotate_token_hash,
           state, in_flight_until, lease_id, last_attempt_at, last_success_at,
           encrypted_payload, delivery_expires_at
         )
         SELECT ?, ?, ?, NULL, 'idle', NULL, NULL, 0, ?, NULL, NULL
         WHERE EXISTS (
           SELECT 1 FROM pair_sessions
           WHERE nonce = ? AND from_id = ? AND state = 'pending' AND expires_at > ?
         )
         ON CONFLICT(bot_user_id) DO UPDATE SET
           rotate_token_hash = excluded.rotate_token_hash,
           next_rotate_token_hash = NULL,
           state = 'idle',
           in_flight_until = NULL,
           lease_id = NULL,
           last_success_at = excluded.last_success_at,
           encrypted_payload = NULL,
           delivery_expires_at = NULL
         WHERE managed_bots.owner_user_id = excluded.owner_user_id`,
      ).bind(
        botUserId,
        ownerUserId,
        rotateHash,
        commitNow,
        pending.nonce,
        ownerUserId,
        commitNow,
      ),
      env.DB.prepare(
        `UPDATE pair_sessions
         SET state = 'delivered', encrypted_payload = ?, delivery_expires_at = ?
         WHERE nonce = ? AND from_id = ? AND state = 'pending' AND expires_at > ?
           AND EXISTS (
             SELECT 1 FROM managed_bots
             WHERE bot_user_id = ? AND owner_user_id = ? AND rotate_token_hash = ?
           )`,
      ).bind(
        encryptedPayload,
        deliveryExpiresAt,
        pending.nonce,
        ownerUserId,
        commitNow,
        botUserId,
        ownerUserId,
        rotateHash,
      ),
    ]);

    const botUpserted = (batchRes[0]?.meta?.changes ?? 0) === 1;
    const pairUpdated = (batchRes[1]?.meta?.changes ?? 0) === 1;

    if (!botUpserted || !pairUpdated) {
      await env.DB.prepare(
        `DELETE FROM pair_sessions WHERE nonce = ? AND state = 'pending'`,
      )
        .bind(pending.nonce)
        .run();
      await sendPlainMessage(
        env.MANAGER_BOT_TOKEN,
        ownerUserId,
        'تعذر إتمام ربط البوت. تأكد من أن الجلسة لم تنتهِ وأن البوت غير مملوك لحساب آخر.',
        true,
        fetchFn,
        telegramOpts,
      ).catch(() => {});
      return jsonResponse({ ok: true });
    }

    await sendPlainMessage(
      env.MANAGER_BOT_TOKEN,
      ownerUserId,
      'تم ربط البوت بنجاح! يمكنك العودة إلى تطبيق HaramLite الآن.',
      true,
      fetchFn,
      telegramOpts,
    ).catch(() => {});
    return jsonResponse({ ok: true });
  }

  return jsonResponse({ ok: true });
}
