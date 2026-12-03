import { describe, expect, it } from 'vitest';
import { decryptPayload, encryptPayload, sha256Hex } from '../src/crypto';
import { createWorkerHandler, type Env, type RateLimitBinding } from '../src/index';
import type { FetchFn } from '../src/telegram';
import { SqliteD1Database } from './d1-sqlite';

const TEST_ENC_KEY = 'MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY='; // 32 bytes base64
const TEST_WEBHOOK_SECRET = 'whsec_test_secret_token_0123456789abcdef';
const TEST_MANAGER_TOKEN = '999000111:AA_TEST_MANAGER_TOKEN';

function makeLimiter(maxCalls = 100): RateLimitBinding & { calls: number } {
  const state = {
    calls: 0,
    async limit() {
      state.calls += 1;
      return { success: state.calls <= maxCalls };
    },
  };
  return state;
}

interface TgCall {
  method: string;
  body: Record<string, unknown>;
}

function makeHarness(opts?: {
  startLimit?: number;
  pollLimit?: number;
  replaceLimit?: number;
  initialNow?: number;
}) {
  const db = new SqliteD1Database();
  let now = opts?.initialNow ?? 1_700_000_000;
  const tgCalls: TgCall[] = [];
  let nextManagedToken = '555000111:AA_MANAGED_TOKEN_1';
  let nextReplaceToken = '555000111:AA_MANAGED_TOKEN_2';
  let failReplace = false;

  const fetchFn: FetchFn = async (input, init) => {
    const url = String(input);
    const method = url.split('/').pop() ?? '';
    const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
    tgCalls.push({ method, body });

    if (method === 'getManagedBotToken') {
      return new Response(JSON.stringify({ ok: true, result: nextManagedToken }), { status: 200 });
    }
    if (method === 'replaceManagedBotToken') {
      if (failReplace) {
        return new Response(
          JSON.stringify({ ok: false, error_code: 502, description: 'Bad Gateway' }),
          { status: 502 },
        );
      }
      return new Response(JSON.stringify({ ok: true, result: nextReplaceToken }), { status: 200 });
    }
    return new Response(JSON.stringify({ ok: true, result: { message_id: 1 } }), { status: 200 });
  };

  const rlStart = makeLimiter(opts?.startLimit ?? 100);
  const rlPoll = makeLimiter(opts?.pollLimit ?? 100);
  const rlReplace = makeLimiter(opts?.replaceLimit ?? 100);

  const env: Env = {
    DB: db as unknown as D1Database,
    RL_START: rlStart,
    RL_POLL: rlPoll,
    RL_REPLACE: rlReplace,
    MANAGER_BOT_USERNAME: 'HaramLite_bot',
    ROTATE_COOLDOWN_SECS: '60',
    ROTATE_LEASE_SECS: '30',
    MANAGER_BOT_TOKEN: TEST_MANAGER_TOKEN,
    WEBHOOK_SECRET: TEST_WEBHOOK_SECRET,
    PAYLOAD_ENC_KEY: TEST_ENC_KEY,
  };

  const handler = createWorkerHandler({
    nowSec: () => now,
    fetchFn,
  });

  const post = (path: string, body?: unknown, headers?: Record<string, string>) =>
    handler.fetch(
      new Request(`https://tg.haramlite.com${path}`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'CF-Connecting-IP': '198.51.100.10',
          ...(headers ?? {}),
        },
        body: body !== undefined ? JSON.stringify(body) : undefined,
      }),
      env,
    );

  const webhook = (update: unknown, secret = TEST_WEBHOOK_SECRET) =>
    post('/tg/webhook', update, secret ? { 'X-Telegram-Bot-Api-Secret-Token': secret } : {});

  return {
    db,
    env,
    handler,
    tgCalls,
    rlStart,
    rlPoll,
    rlReplace,
    post,
    webhook,
    getNow: () => now,
    advanceTime: (secs: number) => {
      now += secs;
    },
    setNextManagedToken: (t: string) => {
      nextManagedToken = t;
    },
    setNextReplaceToken: (t: string) => {
      nextReplaceToken = t;
    },
    setFailReplace: (v: boolean) => {
      failReplace = v;
    },
  };
}

describe('haramlite-tg-broker Worker', () => {
  it('rejects missing or wrong webhook secret before touching D1 and sets Cache-Control: no-store', async () => {
    const h = makeHarness();
    h.db.resetCounters();

    const r1 = await h.post('/tg/webhook', { update_id: 1 });
    expect(r1.status).toBe(401);
    expect(r1.headers.get('Cache-Control')).toBe('no-store');

    const r2 = await h.webhook({ update_id: 2 }, 'wrong-secret');
    expect(r2.status).toBe(401);
    expect(r2.headers.get('Cache-Control')).toBe('no-store');

    expect(h.db.reads).toBe(0);
    expect(h.db.writes).toBe(0);
  });

  it('rejects malformed nonce before querying D1 in poll/ack/webhook', async () => {
    const h = makeHarness();
    h.db.resetCounters();

    const pollRes = await h.post(
      '/tg/pair/poll',
      { nonce: 'not-a-valid-nonce' },
      { Authorization: 'Bearer valid_looking_secret' },
    );
    expect(pollRes.status).toBe(400);
    expect(pollRes.headers.get('Cache-Control')).toBe('no-store');

    const ackRes = await h.post(
      '/tg/pair/ack',
      { nonce: '../evil' },
      { Authorization: 'Bearer valid_looking_secret' },
    );
    expect(ackRes.status).toBe(400);

    const whRes = await h.webhook({
      update_id: 10,
      message: {
        from: { id: 42, is_bot: false },
        chat: { id: 42, type: 'private' },
        text: '/start pair_badnonce',
      },
    });
    expect(whRes.status).toBe(200);
    expect(h.db.reads).toBe(0);
    expect(h.db.writes).toBe(0);
  });

  it('completes full QR pairing flow with user_id parameter, read-only repeatable poll, and ack cleanup', async () => {
    const h = makeHarness();

    const startRes = await h.post('/tg/pair/start');
    expect(startRes.status).toBe(200);
    expect(startRes.headers.get('Cache-Control')).toBe('no-store');
    const startData = (await startRes.json()) as {
      nonce: string;
      secret: string;
      qr_url: string;
      expires_in: number;
    };
    expect(startData.nonce).toMatch(/^[0-9a-f]{32}$/);
    expect(startData.qr_url).toBe(`https://t.me/HaramLite_bot?start=pair_${startData.nonce}`);
    expect(startData.expires_in).toBe(300);

    // 1. User taps /start pair_<nonce>
    const wh1 = await h.webhook({
      update_id: 100,
      message: {
        from: { id: 7001, is_bot: false },
        chat: { id: 7001, type: 'private' },
        text: `/start pair_${startData.nonce}`,
      },
    });
    expect(wh1.status).toBe(200);
    expect(h.tgCalls).toHaveLength(1);
    expect(h.tgCalls[0].method).toBe('sendMessage');
    const rm = h.tgCalls[0].body.reply_markup as Record<string, unknown>;
    expect(rm.resize_keyboard).toBe(true);
    expect(rm.one_time_keyboard).toBe(true);
    const kb = rm.keyboard as Array<Array<{ request_managed_bot?: { request_id: number } }>>;
    expect(Number.isInteger(kb[0][0].request_managed_bot?.request_id)).toBe(true);

    // 2. Poll before managed_bot arrives -> pending (0 D1 writes)
    h.db.resetCounters();
    const pollPending = await h.post(
      '/tg/pair/poll',
      { nonce: startData.nonce },
      { Authorization: `Bearer ${startData.secret}` },
    );
    expect(pollPending.status).toBe(200);
    expect(await pollPending.json()).toEqual({ status: 'pending' });
    expect(h.db.reads).toBe(1);
    expect(h.db.writes).toBe(0);

    // 3. Telegram sends Update.managed_bot
    const wh2 = await h.webhook({
      update_id: 101,
      managed_bot: {
        user: { id: 7001 },
        bot: { id: 88001 },
      },
    });
    expect(wh2.status).toBe(200);
    const getTokenCall = h.tgCalls.find((c) => c.method === 'getManagedBotToken');
    expect(getTokenCall?.body).toEqual({ user_id: 88001 });
    const confirmMsg = h.tgCalls[h.tgCalls.length - 1];
    expect(confirmMsg.method).toBe('sendMessage');
    expect(confirmMsg.body.reply_markup).toEqual({ remove_keyboard: true });

    // 4. Poll can be called twice before ack without losing payload (0 D1 writes)
    h.db.resetCounters();
    const poll1 = await h.post(
      '/tg/pair/poll',
      { nonce: startData.nonce },
      { Authorization: `Bearer ${startData.secret}` },
    );
    const poll2 = await h.post(
      '/tg/pair/poll',
      { nonce: startData.nonce },
      { Authorization: `Bearer ${startData.secret}` },
    );
    expect(poll1.status).toBe(200);
    expect(poll2.status).toBe(200);
    const p1 = (await poll1.json()) as Record<string, unknown>;
    const p2 = (await poll2.json()) as Record<string, unknown>;
    expect(p1).toEqual(p2);
    expect(p1).toMatchObject({
      status: 'delivered',
      bot_token: '555000111:AA_MANAGED_TOKEN_1',
      bot_user_id: 88001,
      owner_user_id: 7001,
    });
    expect(typeof p1.rotate_token).toBe('string');
    expect(h.db.writes).toBe(0);

    // 5. Ack deletes pair_sessions row -> next poll returns 404
    const ack = await h.post(
      '/tg/pair/ack',
      { nonce: startData.nonce },
      { Authorization: `Bearer ${startData.secret}` },
    );
    expect(ack.status).toBe(200);
    const afterAck = await h.post(
      '/tg/pair/poll',
      { nonce: startData.nonce },
      { Authorization: `Bearer ${startData.secret}` },
    );
    expect(afterAck.status).toBe(404);
  });

  it('replaces an older pending session atomically when same user scans a second QR', async () => {
    const h = makeHarness();
    const s1 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    const s2 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };

    await h.webhook({
      update_id: 1,
      message: { from: { id: 7002, is_bot: false }, chat: { id: 7002, type: 'private' }, text: `/start pair_${s1.nonce}` },
    });
    await h.webhook({
      update_id: 2,
      message: { from: { id: 7002, is_bot: false }, chat: { id: 7002, type: 'private' }, text: `/start pair_${s2.nonce}` },
    });

    const p1 = await h.post('/tg/pair/poll', { nonce: s1.nonce }, { Authorization: `Bearer ${s1.secret}` });
    expect(p1.status).toBe(404);
    const p2 = await h.post('/tg/pair/poll', { nonce: s2.nonce }, { Authorization: `Bearer ${s2.secret}` });
    expect(await p2.json()).toEqual({ status: 'pending' });
  });

  it('ignores Update.managed_bot when no active pending session exists (e.g. token rotation update)', async () => {
    const h = makeHarness();
    const res = await h.webhook({
      update_id: 50,
      managed_bot: { user: { id: 7003 }, bot: { id: 88003 } },
    });
    expect(res.status).toBe(200);
    expect(h.tgCalls).toHaveLength(0);
  });

  it('allows same owner to re-pair same bot_user_id via ON CONFLICT while blocking a different owner', async () => {
    const h = makeHarness();

    // Owner 7010 pairs bot 88010
    const s1 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 1,
      message: { from: { id: 7010, is_bot: false }, chat: { id: 7010, type: 'private' }, text: `/start pair_${s1.nonce}` },
    });
    await h.webhook({ update_id: 2, managed_bot: { user: { id: 7010 }, bot: { id: 88010 } } });
    await h.post('/tg/pair/ack', { nonce: s1.nonce }, { Authorization: `Bearer ${s1.secret}` });

    // Same owner re-pairs bot 88010
    h.setNextManagedToken('555000111:AA_REPAIRED_SAME_OWNER');
    const s2 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 3,
      message: { from: { id: 7010, is_bot: false }, chat: { id: 7010, type: 'private' }, text: `/start pair_${s2.nonce}` },
    });
    const whRePair = await h.webhook({ update_id: 4, managed_bot: { user: { id: 7010 }, bot: { id: 88010 } } });
    expect(whRePair.status).toBe(200);
    const pollRePair = await h.post('/tg/pair/poll', { nonce: s2.nonce }, { Authorization: `Bearer ${s2.secret}` });
    expect(pollRePair.status).toBe(200);
    expect(await pollRePair.json()).toMatchObject({
      status: 'delivered',
      bot_token: '555000111:AA_REPAIRED_SAME_OWNER',
    });

    // Different owner 7099 attempts to claim bot 88010 -> blocked & session deleted
    const s3 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 5,
      message: { from: { id: 7099, is_bot: false }, chat: { id: 7099, type: 'private' }, text: `/start pair_${s3.nonce}` },
    });
    const whHijack = await h.webhook({ update_id: 6, managed_bot: { user: { id: 7099 }, bot: { id: 88010 } } });
    expect(whHijack.status).toBe(200);
    const pollHijack = await h.post('/tg/pair/poll', { nonce: s3.nonce }, { Authorization: `Bearer ${s3.secret}` });
    expect(pollHijack.status).toBe(404);
  });

  it('enforces AES-GCM AAD binding so payloads cannot be swapped across rows', async () => {
    const sealed = await encryptPayload(TEST_ENC_KEY, '{"bot_token":"secret"}', 'pair:nonce_a');
    expect(await decryptPayload(TEST_ENC_KEY, sealed, 'pair:nonce_a')).toBe('{"bot_token":"secret"}');
    await expect(decryptPayload(TEST_ENC_KEY, sealed, 'pair:nonce_b')).rejects.toThrow();
    await expect(decryptPayload(TEST_ENC_KEY, sealed, 'bot:88001')).rejects.toThrow();
  });

  it('handles token rotation, idempotent redelivery, dropped-ack implicit promotion before delivery expiry, 409/429, and upstream failure release', async () => {
    const h = makeHarness();

    // Seed paired bot (T1)
    const s = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 1,
      message: { from: { id: 7020, is_bot: false }, chat: { id: 7020, type: 'private' }, text: `/start pair_${s.nonce}` },
    });
    await h.webhook({ update_id: 2, managed_bot: { user: { id: 7020 }, bot: { id: 88020 } } });
    const paired = (await (
      await h.post('/tg/pair/poll', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` })
    ).json()) as { rotate_token: string };
    const t1 = paired.rotate_token;
    await h.post('/tg/pair/ack', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` });

    // 1. Rotate T1 -> T2 (without calling /tg/token/ack yet)
    h.tgCalls.length = 0;
    h.setNextReplaceToken('555000111:AA_ROTATED_2');
    const rot1 = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t1}` },
    );
    expect(rot1.status).toBe(200);
    const r1Body = (await rot1.json()) as { bot_token: string; rotate_token: string };
    expect(r1Body.bot_token).toBe('555000111:AA_ROTATED_2');
    const t2 = r1Body.rotate_token;
    expect(h.tgCalls).toHaveLength(1);
    expect(h.tgCalls[0]).toEqual({ method: 'replaceManagedBotToken', body: { user_id: 88020 } });

    // 2. Idempotent redelivery with T1 during active delivery window (0 Telegram calls, 0 D1 writes)
    h.db.resetCounters();
    const redeliver = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t1}` },
    );
    expect(redeliver.status).toBe(200);
    expect(await redeliver.json()).toEqual(r1Body);
    expect(h.tgCalls).toHaveLength(1);
    expect(h.db.writes).toBe(0);

    // 3. CRITICAL FIX #2: Client saved T2, ack DROPPED, cooldown (60s) expires while delivery_expires_at (300s) is STILL active!
    // Calling /tg/token/replace with T2 must implicitly promote T2 and rotate to T3.
    h.advanceTime(61);
    h.setNextReplaceToken('555000111:AA_ROTATED_3');
    const rot2 = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t2}` },
    );
    expect(rot2.status).toBe(200);
    const r2Body = (await rot2.json()) as { bot_token: string; rotate_token: string };
    expect(r2Body.bot_token).toBe('555000111:AA_ROTATED_3');
    const t3 = r2Body.rotate_token;

    // Explicit ack promotes T3
    const ack3 = await h.post(
      '/tg/token/ack',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t3}` },
    );
    expect(ack3.status).toBe(200);
    // Idempotent retry of ack3 still returns 200
    const ack3Retry = await h.post(
      '/tg/token/ack',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t3}` },
    );
    expect(ack3Retry.status).toBe(200);

    // 4. Cooldown enforcement returns 429 + Retry-After
    const cooldownRes = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t3}` },
    );
    expect(cooldownRes.status).toBe(429);
    expect(Number(cooldownRes.headers.get('Retry-After'))).toBeGreaterThan(0);

    // 5. Concurrent in_flight returns 409 Conflict + Retry-After
    h.advanceTime(61);
    h.db.raw
      .prepare(`UPDATE managed_bots SET state = 'in_flight', in_flight_until = ? WHERE bot_user_id = 88020`)
      .run(h.getNow() + 20);
    const conflictRes = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t3}` },
    );
    expect(conflictRes.status).toBe(409);
    expect(conflictRes.headers.get('Retry-After')).toBe('20');

    // 6. Expired in_flight lease is reclaimed automatically; Telegram failure releases lease immediately
    h.advanceTime(25);
    h.setFailReplace(true);
    const failRes = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88020 },
      { Authorization: `Bearer ${t3}` },
    );
    expect(failRes.status).toBe(502);
    const rowAfterFail = h.db.raw
      .prepare(`SELECT state, in_flight_until FROM managed_bots WHERE bot_user_id = 88020`)
      .get() as { state: string; in_flight_until: number | null };
    expect(rowAfterFail.state).toBe('idle');
    expect(rowAfterFail.in_flight_until).toBeNull();
  });

  it('clears stale next_rotate_token_hash when old token rotates after delivery window expired', async () => {
    const h = makeHarness();
    const s = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 1,
      message: { from: { id: 7030, is_bot: false }, chat: { id: 7030, type: 'private' }, text: `/start pair_${s.nonce}` },
    });
    await h.webhook({ update_id: 2, managed_bot: { user: { id: 7030 }, bot: { id: 88030 } } });
    const t1 = (
      (await (await h.post('/tg/pair/poll', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` })).json()) as {
        rotate_token: string;
      }
    ).rotate_token;
    await h.post('/tg/pair/ack', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` });

    // T1 -> T2, ack dropped
    const r1 = (await (
      await h.post('/tg/token/replace', { bot_user_id: 88030 }, { Authorization: `Bearer ${t1}` })
    ).json()) as { rotate_token: string };
    const t2 = r1.rotate_token;

    // Advance past delivery_expires_at (300s) -> client still holds T1, rotates again with T1 -> T3
    h.advanceTime(301);
    h.setNextReplaceToken('555000111:AA_ROTATED_AFTER_EXPIRY');
    const r2 = await h.post('/tg/token/replace', { bot_user_id: 88030 }, { Authorization: `Bearer ${t1}` });
    expect(r2.status).toBe(200);

    // T2 is no longer accepted once T1 took a new lease
    const t2Attempt = await h.post('/tg/token/ack', { bot_user_id: 88030 }, { Authorization: `Bearer ${t2}` });
    expect(t2Attempt.status).toBe(401);
  });

  it('cron cleanup purges expired sessions/payloads and releases expired leases while preserving next_rotate_token_hash', async () => {
    const h = makeHarness();

    // 1. Create an unstarted pair session that will expire
    const sExp = (await (await h.post('/tg/pair/start')).json()) as { nonce: string };

    // 2. Pair a bot and trigger un-acked rotation
    const s = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 1,
      message: { from: { id: 7040, is_bot: false }, chat: { id: 7040, type: 'private' }, text: `/start pair_${s.nonce}` },
    });
    await h.webhook({ update_id: 2, managed_bot: { user: { id: 7040 }, bot: { id: 88040 } } });
    const t1 = (
      (await (await h.post('/tg/pair/poll', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` })).json()) as {
        rotate_token: string;
      }
    ).rotate_token;
    await h.post('/tg/pair/ack', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` });
    const r1 = (await (
      await h.post('/tg/token/replace', { bot_user_id: 88040 }, { Authorization: `Bearer ${t1}` })
    ).json()) as { rotate_token: string };
    const t2 = r1.rotate_token;

    // 3. Advance 305s so pair session & delivery payload expire, then run scheduled()
    h.advanceTime(305);
    h.tgCalls.length = 0;
    const waits: Promise<unknown>[] = [];
    await h.handler.scheduled(
      {} as ScheduledController,
      h.env,
      { waitUntil: (p: Promise<unknown>) => waits.push(p) } as unknown as ExecutionContext,
    );
    await Promise.all(waits);

    // Cron NEVER calls Telegram
    expect(h.tgCalls).toHaveLength(0);
    // Expired pair_session deleted
    const expRow = h.db.raw.prepare(`SELECT nonce FROM pair_sessions WHERE nonce = ?`).get(sExp.nonce);
    expect(expRow).toBeUndefined();
    // managed_bots cleared payload and reset to idle, but PRESERVED next_rotate_token_hash
    const botRow = h.db.raw
      .prepare(`SELECT state, encrypted_payload, next_rotate_token_hash FROM managed_bots WHERE bot_user_id = 88040`)
      .get() as { state: string; encrypted_payload: string | null; next_rotate_token_hash: string | null };
    expect(botRow.state).toBe('idle');
    expect(botRow.encrypted_payload).toBeNull();
    expect(botRow.next_rotate_token_hash).toBe(await sha256Hex(t2));

    // Late ack with T2 still succeeds after cron!
    const lateAck = await h.post('/tg/token/ack', { bot_user_id: 88040 }, { Authorization: `Bearer ${t2}` });
    expect(lateAck.status).toBe(200);
  });

  it('enforces edge rate limits on start/poll/replace while never IP-rate-limiting /tg/webhook', async () => {
    const h = makeHarness({ startLimit: 1, pollLimit: 1, replaceLimit: 1 });

    expect((await h.post('/tg/pair/start')).status).toBe(200);
    const limitedStart = await h.post('/tg/pair/start');
    expect(limitedStart.status).toBe(429);
    expect(limitedStart.headers.get('Retry-After')).toBe('60');

    // Webhook can be called many times with zero IP rate limiting
    for (let i = 0; i < 15; i++) {
      const w = await h.webhook({ update_id: 1000 + i });
      expect(w.status).toBe(200);
    }
  });
});
