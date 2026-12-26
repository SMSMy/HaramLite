import { describe, expect, it, vi } from 'vitest';
import {
  constantTimeEqual,
  decryptPayload,
  encryptPayload,
  randomBase64Url,
  randomHex,
  sha256Hex,
} from '../src/crypto';
import {
  createWorkerHandler,
  normalizeIpRateLimitKey,
  type Env,
  type RateLimitBinding,
} from '../src/index';
import {
  callTelegram,
  getManagedBotToken,
  replaceManagedBotToken,
  sendManagedBotRequest,
  sendPlainMessage,
  TelegramApiError,
  type FetchFn,
} from '../src/telegram';
import { SqliteD1Database } from './d1-sqlite';

const TEST_ENC_KEY = 'MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY='; // 32 bytes base64
const TEST_WEBHOOK_SECRET = 'whsec_test_secret_token_0123456789abcdef';
const TEST_MANAGER_TOKEN = '999000111:AA_TEST_MANAGER_TOKEN';

interface RecordedRateLimiter extends RateLimitBinding {
  calls: number;
  keys: string[];
  counts: Map<string, number>;
}

function makeLimiter(maxCalls = 100): RecordedRateLimiter {
  const keys: string[] = [];
  const counts = new Map<string, number>();
  const state: RecordedRateLimiter = {
    calls: 0,
    keys,
    counts,
    async limit({ key }) {
      state.calls += 1;
      keys.push(key);
      const next = (counts.get(key) ?? 0) + 1;
      counts.set(key, next);
      return { success: next <= maxCalls };
    },
  };
  return state;
}

interface Deferred<T = void> {
  promise: Promise<T>;
  resolve: (value: T | PromiseLike<T>) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T = void>(): Deferred<T> {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeChunkedStream(chunks: Uint8Array[]): ReadableStream<Uint8Array> {
  let idx = 0;
  return new ReadableStream<Uint8Array>({
    pull(controller) {
      if (idx < chunks.length) {
        controller.enqueue(chunks[idx++]);
      } else {
        controller.close();
      }
    },
  });
}

interface TgCall {
  method: string;
  body: Record<string, unknown>;
  signal?: AbortSignal | null;
}

type TelegramInterceptor = (
  method: string,
  body: Record<string, unknown>,
  init?: RequestInit,
) => Promise<Response | undefined> | Response | undefined;

function makeHarness(opts?: {
  startLimit?: number;
  pollLimit?: number;
  replaceLimit?: number;
  ackLimit?: number;
  initialNow?: number;
  telegramTimeoutMs?: number;
  envOverrides?: Partial<Env>;
}) {
  const db = new SqliteD1Database();
  let now = opts?.initialNow ?? 1_700_000_000;
  const tgCalls: TgCall[] = [];
  let nextManagedToken = '555000111:AA_MANAGED_TOKEN_1';
  let nextReplaceToken = '555000111:AA_MANAGED_TOKEN_2';
  let failReplace = false;
  let onTelegramCall: TelegramInterceptor | undefined;

  const fetchFn: FetchFn = async (input, init) => {
    const url = String(input);
    const method = url.split('/').pop() ?? '';
    const body = JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>;
    tgCalls.push({ method, body, signal: init?.signal });

    if (onTelegramCall) {
      const intercepted = await onTelegramCall(method, body, init);
      if (intercepted) return intercepted;
    }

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
  const rlAck = makeLimiter(opts?.ackLimit ?? 100);

  const env: Env = {
    DB: db as unknown as D1Database,
    RL_START: rlStart,
    RL_POLL: rlPoll,
    RL_REPLACE: rlReplace,
    RL_ACK: rlAck,
    MANAGER_BOT_USERNAME: 'HaramLite_bot',
    ROTATE_COOLDOWN_SECS: '60',
    ROTATE_LEASE_SECS: '30',
    MANAGER_BOT_TOKEN: TEST_MANAGER_TOKEN,
    WEBHOOK_SECRET: TEST_WEBHOOK_SECRET,
    PAYLOAD_ENC_KEY: TEST_ENC_KEY,
    ...(opts?.envOverrides ?? {}),
  };

  const handler = createWorkerHandler({
    nowSec: () => now,
    fetchFn,
    telegramTimeoutMs: opts?.telegramTimeoutMs,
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

  const request = (method: string, path: string, init?: RequestInit) =>
    handler.fetch(new Request(`https://tg.haramlite.com${path}`, { method, ...init }), env);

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
    rlAck,
    post,
    request,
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
    setOnTelegramCall: (fn: TelegramInterceptor | undefined) => {
      onTelegramCall = fn;
    },
  };
}

async function seedPairedBot(
  h: ReturnType<typeof makeHarness>,
  ownerUserId: number,
  botUserId: number,
): Promise<{ rotateToken: string; botToken: string }> {
  const s = (await (await h.post('/tg/pair/start')).json()) as {
    nonce: string;
    secret: string;
  };
  await h.webhook({
    update_id: 1,
    message: {
      from: { id: ownerUserId, is_bot: false },
      chat: { id: ownerUserId, type: 'private' },
      text: `/start pair_${s.nonce}`,
    },
  });
  await h.webhook({
    update_id: 2,
    managed_bot: { user: { id: ownerUserId }, bot: { id: botUserId } },
  });
  const paired = (await (
    await h.post('/tg/pair/poll', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` })
  ).json()) as { rotate_token: string; bot_token: string };
  await h.post('/tg/pair/ack', { nonce: s.nonce }, { Authorization: `Bearer ${s.secret}` });
  return { rotateToken: paired.rotate_token, botToken: paired.bot_token };
}

describe('haramlite-tg-broker Worker', () => {
  it('loads all D1 migrations in sorted order including lease_id and cleanup indexes', () => {
    const db = new SqliteD1Database();
    expect(db.appliedMigrations).toEqual([
      '0001_init.sql',
      '0002_indexes_and_lease.sql',
    ]);

    const cols = db.raw.prepare(`PRAGMA table_info(managed_bots)`).all() as Array<{ name: string }>;
    expect(cols.some((c) => c.name === 'lease_id')).toBe(true);

    const indexes = db.raw
      .prepare(`SELECT name FROM sqlite_master WHERE type = 'index'`)
      .all() as Array<{ name: string }>;
    const idxNames = new Set(indexes.map((i) => i.name));
    expect(idxNames.has('idx_pair_active')).toBe(true);
    expect(idxNames.has('idx_pair_cleanup')).toBe(true);
    expect(idxNames.has('idx_managed_cleanup')).toBe(true);
  });

  it('rejects missing or wrong webhook secret before touching D1 and sets Cache-Control: no-store', async () => {
    const h = makeHarness();
    h.db.resetCounters();

    const r1 = await h.post('/tg/webhook', { update_id: 1 });
    expect(r1.status).toBe(401);
    expect(r1.headers.get('Cache-Control')).toBe('no-store');

    const r2 = await h.webhook({ update_id: 2 }, 'wrong-secret');
    expect(r2.status).toBe(401);
    expect(r2.headers.get('Cache-Control')).toBe('no-store');

    // Secret longer than 256 chars is rejected before SHA-256 or D1 access
    const r3 = await h.webhook({ update_id: 3 }, 'a'.repeat(257));
    expect(r3.status).toBe(401);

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

  it('returns 200 on GET /tg/health, 405 on wrong HTTP methods, 404 on unknown routes, and 503 when required env vars are missing', async () => {
    const h = makeHarness();

    const healthOk = await h.request('GET', '/tg/health');
    expect(healthOk.status).toBe(200);
    expect(await healthOk.json()).toEqual({ ok: true });

    const healthPost = await h.post('/tg/health');
    expect(healthPost.status).toBe(405);

    const startGet = await h.request('GET', '/tg/pair/start');
    expect(startGet.status).toBe(405);

    const replacePut = await h.request('PUT', '/tg/token/replace');
    expect(replacePut.status).toBe(405);

    const unknownPost = await h.post('/tg/does-not-exist', {});
    expect(unknownPost.status).toBe(404);

    // Missing MANAGER_BOT_USERNAME -> sanitized 503
    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const hNoUser = makeHarness({ envOverrides: { MANAGER_BOT_USERNAME: '   ' } });
      const resNoUser = await hNoUser.post('/tg/pair/start');
      expect(resNoUser.status).toBe(503);
      const bodyNoUser = await resNoUser.text();
      expect(bodyNoUser).toBe(JSON.stringify({ error: 'service_unavailable' }));
      expect(bodyNoUser).not.toContain('MANAGER_BOT_USERNAME');

      // Missing PAYLOAD_ENC_KEY -> sanitized 503
      const hNoKey = makeHarness({ envOverrides: { PAYLOAD_ENC_KEY: '' } });
      const resNoKey = await hNoKey.post('/tg/pair/start');
      expect(resNoKey.status).toBe(503);
      const bodyNoKey = await resNoKey.text();
      expect(bodyNoKey).toBe(JSON.stringify({ error: 'service_unavailable' }));
      expect(bodyNoKey).not.toContain('PAYLOAD_ENC_KEY');

      expect(errSpy).toHaveBeenCalledTimes(2);
      const logged = JSON.parse(String(errSpy.mock.calls[0][0])) as Record<string, unknown>;
      expect(logged.event).toBe('pair_start_misconfigured');
    } finally {
      errSpy.mockRestore();
    }
  });

  it('returns 410 Gone when polling an expired awaiting_start, pending, or delivered pairing session', async () => {
    const h = makeHarness();

    // 1. Expired awaiting_start session (exact boundary expires_at <= now)
    const s1 = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };
    h.advanceTime(300);
    const poll1 = await h.post(
      '/tg/pair/poll',
      { nonce: s1.nonce },
      { Authorization: `Bearer ${s1.secret}` },
    );
    expect(poll1.status).toBe(410);
    expect(await poll1.json()).toEqual({ status: 'expired' });

    // 2. Expired delivered session
    const s2 = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };
    await h.webhook({
      update_id: 1,
      message: {
        from: { id: 7050, is_bot: false },
        chat: { id: 7050, type: 'private' },
        text: `/start pair_${s2.nonce}`,
      },
    });
    await h.webhook({ update_id: 2, managed_bot: { user: { id: 7050 }, bot: { id: 88050 } } });
    h.advanceTime(300);
    const poll2 = await h.post(
      '/tg/pair/poll',
      { nonce: s2.nonce },
      { Authorization: `Bearer ${s2.secret}` },
    );
    expect(poll2.status).toBe(410);
    expect(await poll2.json()).toEqual({ status: 'expired' });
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
    expect(h.tgCalls[0].signal).toBeInstanceOf(AbortSignal);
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

  it('allows same owner to re-pair same bot_user_id via ON CONFLICT while blocking a different owner before getManagedBotToken', async () => {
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

    // Different owner 7099 attempts to claim bot 88010 -> blocked BEFORE getManagedBotToken & session deleted
    const s3 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string; secret: string };
    await h.webhook({
      update_id: 5,
      message: { from: { id: 7099, is_bot: false }, chat: { id: 7099, type: 'private' }, text: `/start pair_${s3.nonce}` },
    });
    h.tgCalls.length = 0;
    const whHijack = await h.webhook({ update_id: 6, managed_bot: { user: { id: 7099 }, bot: { id: 88010 } } });
    expect(whHijack.status).toBe(200);
    expect(h.tgCalls.filter((c) => c.method === 'getManagedBotToken')).toHaveLength(0);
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
    const { rotateToken: t1 } = await seedPairedBot(h, 7020, 88020);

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
    expect(h.tgCalls[0]).toMatchObject({ method: 'replaceManagedBotToken', body: { user_id: 88020 } });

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

    // 3. Client saved T2, ack DROPPED, cooldown (60s) expires while delivery_expires_at (300s) is STILL active!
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
      .prepare(`UPDATE managed_bots SET state = 'in_flight', in_flight_until = ?, lease_id = 'existing_lease' WHERE bot_user_id = 88020`)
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
    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const failRes = await h.post(
        '/tg/token/replace',
        { bot_user_id: 88020 },
        { Authorization: `Bearer ${t3}` },
      );
      expect(failRes.status).toBe(502);
    } finally {
      errSpy.mockRestore();
    }
    const rowAfterFail = h.db.raw
      .prepare(`SELECT state, in_flight_until, lease_id FROM managed_bots WHERE bot_user_id = 88020`)
      .get() as { state: string; in_flight_until: number | null; lease_id: string | null };
    expect(rowAfterFail.state).toBe('idle');
    expect(rowAfterFail.in_flight_until).toBeNull();
    expect(rowAfterFail.lease_id).toBeNull();
  });

  it('clears stale next_rotate_token_hash when old token rotates after delivery window expired, while preserving it on 502 failure', async () => {
    const h = makeHarness();
    const { rotateToken: t1 } = await seedPairedBot(h, 7030, 88030);

    // T1 -> T2, ack dropped
    const r1 = (await (
      await h.post('/tg/token/replace', { bot_user_id: 88030 }, { Authorization: `Bearer ${t1}` })
    ).json()) as { rotate_token: string };
    const t2 = r1.rotate_token;

    // Advance past delivery_expires_at (300s) -> Telegram 502 must NOT wipe next_rotate_token_hash (F-P1-26b)
    h.advanceTime(301);
    h.setFailReplace(true);
    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const failRes = await h.post(
        '/tg/token/replace',
        { bot_user_id: 88030 },
        { Authorization: `Bearer ${t1}` },
      );
      expect(failRes.status).toBe(502);
    } finally {
      errSpy.mockRestore();
    }
    const rowAfter502 = h.db.raw
      .prepare(`SELECT next_rotate_token_hash FROM managed_bots WHERE bot_user_id = 88030`)
      .get() as { next_rotate_token_hash: string | null };
    expect(rowAfter502.next_rotate_token_hash).toBe(await sha256Hex(t2));

    // Advance past cooldown -> T1 succeeds rotating to T3 -> T2 is now invalidated
    h.advanceTime(61);
    h.setFailReplace(false);
    h.setNextReplaceToken('555000111:AA_ROTATED_AFTER_EXPIRY');
    const r2 = await h.post('/tg/token/replace', { bot_user_id: 88030 }, { Authorization: `Bearer ${t1}` });
    expect(r2.status).toBe(200);

    const t2Attempt = await h.post('/tg/token/ack', { bot_user_id: 88030 }, { Authorization: `Bearer ${t2}` });
    expect(t2Attempt.status).toBe(401);
  });

  it('cron cleanup purges expired sessions/payloads and NULL-deadline rows and releases expired leases while preserving next_rotate_token_hash', async () => {
    const h = makeHarness();

    // 1. Create an unstarted pair session that will expire + a delivered pair_session with NULL delivery_expires_at
    const sExp = (await (await h.post('/tg/pair/start')).json()) as { nonce: string };
    const sNull = (await (await h.post('/tg/pair/start')).json()) as { nonce: string };
    h.db.raw
      .prepare(`UPDATE pair_sessions SET state = 'delivered', delivery_expires_at = NULL WHERE nonce = ?`)
      .run(sNull.nonce);

    // 2. Pair a bot and trigger un-acked rotation
    const { rotateToken: t1 } = await seedPairedBot(h, 7040, 88040);
    const r1 = (await (
      await h.post('/tg/token/replace', { bot_user_id: 88040 }, { Authorization: `Bearer ${t1}` })
    ).json()) as { rotate_token: string };
    const t2 = r1.rotate_token;

    // Also seed a second bot with state='in_flight', in_flight_until=NULL, lease_id='orphan'
    await seedPairedBot(h, 7041, 88041);
    h.db.raw
      .prepare(`UPDATE managed_bots SET state = 'in_flight', in_flight_until = NULL, lease_id = 'orphan' WHERE bot_user_id = 88041`)
      .run();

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
    // Expired & NULL-deadline pair_sessions deleted
    expect(h.db.raw.prepare(`SELECT nonce FROM pair_sessions WHERE nonce = ?`).get(sExp.nonce)).toBeUndefined();
    expect(h.db.raw.prepare(`SELECT nonce FROM pair_sessions WHERE nonce = ?`).get(sNull.nonce)).toBeUndefined();

    // managed_bots cleared payload and reset to idle, but PRESERVED next_rotate_token_hash
    const botRow = h.db.raw
      .prepare(`SELECT state, encrypted_payload, next_rotate_token_hash, lease_id FROM managed_bots WHERE bot_user_id = 88040`)
      .get() as {
      state: string;
      encrypted_payload: string | null;
      next_rotate_token_hash: string | null;
      lease_id: string | null;
    };
    expect(botRow.state).toBe('idle');
    expect(botRow.encrypted_payload).toBeNull();
    expect(botRow.lease_id).toBeNull();
    expect(botRow.next_rotate_token_hash).toBe(await sha256Hex(t2));

    // Orphan in_flight row with NULL in_flight_until reset to idle and lease_id cleared
    const orphanRow = h.db.raw
      .prepare(`SELECT state, in_flight_until, lease_id FROM managed_bots WHERE bot_user_id = 88041`)
      .get() as { state: string; in_flight_until: number | null; lease_id: string | null };
    expect(orphanRow).toEqual({ state: 'idle', in_flight_until: null, lease_id: null });

    // Late ack with T2 still succeeds after cron!
    const lateAck = await h.post('/tg/token/ack', { bot_user_id: 88040 }, { Authorization: `Bearer ${t2}` });
    expect(lateAck.status).toBe(200);
  });

  it('enforces edge rate limits on start/poll/replace/ack with per-key tracking while never IP-rate-limiting /tg/webhook', async () => {
    const h = makeHarness({ startLimit: 1, pollLimit: 1, replaceLimit: 1, ackLimit: 1 });

    // /tg/pair/start
    const start1 = await h.post('/tg/pair/start');
    expect(start1.status).toBe(200);
    const { nonce, secret } = (await start1.json()) as { nonce: string; secret: string };
    const limitedStart = await h.post('/tg/pair/start');
    expect(limitedStart.status).toBe(429);
    expect(limitedStart.headers.get('Retry-After')).toBe('60');
    expect(h.rlStart.keys).toEqual(['ip:198.51.100.10', 'ip:198.51.100.10']);

    // /tg/pair/poll
    const poll1 = await h.post('/tg/pair/poll', { nonce }, { Authorization: `Bearer ${secret}` });
    expect(poll1.status).toBe(200);
    const limitedPoll = await h.post('/tg/pair/poll', { nonce }, { Authorization: `Bearer ${secret}` });
    expect(limitedPoll.status).toBe(429);
    expect(limitedPoll.headers.get('Retry-After')).toBe('60');
    expect(h.rlPoll.keys).toEqual(['ip:198.51.100.10', 'ip:198.51.100.10']);

    // /tg/token/replace
    const replace1 = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88101 },
      { Authorization: 'Bearer some_token' },
    );
    expect(replace1.status).toBe(404);
    const limitedReplace = await h.post(
      '/tg/token/replace',
      { bot_user_id: 88101 },
      { Authorization: 'Bearer some_token' },
    );
    expect(limitedReplace.status).toBe(429);
    expect(limitedReplace.headers.get('Retry-After')).toBe('60');
    expect(h.rlReplace.keys).toEqual(['ip:198.51.100.10', 'bot:88101', 'ip:198.51.100.10']);

    // /tg/pair/ack + /tg/token/ack via RL_ACK
    const ack1 = await h.post('/tg/pair/ack', { nonce }, { Authorization: `Bearer ${secret}` });
    expect(ack1.status).toBe(200);
    const limitedAck = await h.post(
      '/tg/token/ack',
      { bot_user_id: 88101 },
      { Authorization: 'Bearer some_token' },
    );
    expect(limitedAck.status).toBe(429);
    expect(limitedAck.headers.get('Retry-After')).toBe('60');
    expect(h.rlAck.keys).toEqual(['ip:198.51.100.10', 'ip:198.51.100.10']);

    // Webhook can be called many times with zero IP rate limiting
    for (let i = 0; i < 15; i++) {
      const w = await h.webhook({ update_id: 1000 + i });
      expect(w.status).toBe(200);
    }
  });

  // ── Mandatory PR-1D Regression Tests ──────────────────────────────────────

  it('late_rotate_after_lease_expiry_returns_409_and_never_clobbers_newer_rotation', async () => {
    const h = makeHarness();
    const { rotateToken: t1 } = await seedPairedBot(h, 7101, 89001);

    const lateStarted = createDeferred<void>();
    const lateRelease = createDeferred<Response>();
    let replaceCallNum = 0;

    h.setOnTelegramCall((method) => {
      if (method !== 'replaceManagedBotToken') return undefined;
      replaceCallNum += 1;
      if (replaceCallNum === 1) {
        lateStarted.resolve();
        return lateRelease.promise;
      }
      return new Response(JSON.stringify({ ok: true, result: '555000111:AA_FRESH_TOKEN' }), {
        status: 200,
      });
    });

    // Request A acquires lease L1 and hangs inside Telegram API
    const reqA = h.post(
      '/tg/token/replace',
      { bot_user_id: 89001 },
      { Authorization: `Bearer ${t1}` },
    );
    await lateStarted.promise;

    // Lease expires (ROTATE_LEASE_SECS = 30)
    h.advanceTime(31);

    // Request B reclaims lease with L2 and completes cleanly
    const resB = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89001 },
      { Authorization: `Bearer ${t1}` },
    );
    expect(resB.status).toBe(200);
    const bodyB = (await resB.json()) as { bot_token: string; rotate_token: string };
    expect(bodyB.bot_token).toBe('555000111:AA_FRESH_TOKEN');

    // Now Request A finally resolves with a stale revoked token
    lateRelease.resolve(
      new Response(JSON.stringify({ ok: true, result: '555000111:AA_STALE_REVOKED_TOKEN' }), {
        status: 200,
      }),
    );
    const resA = await reqA;
    expect(resA.status).toBe(409);
    const bodyAText = await resA.text();
    expect(bodyAText).not.toContain('AA_STALE_REVOKED_TOKEN');

    // D1 row MUST still hold Request B's delivered payload & next_rotate_token_hash
    const row = h.db.raw
      .prepare(`SELECT state, next_rotate_token_hash, encrypted_payload FROM managed_bots WHERE bot_user_id = 89001`)
      .get() as { state: string; next_rotate_token_hash: string; encrypted_payload: string };
    expect(row.state).toBe('delivered');
    expect(row.next_rotate_token_hash).toBe(await sha256Hex(bodyB.rotate_token));
    const decrypted = JSON.parse(
      await decryptPayload(TEST_ENC_KEY, row.encrypted_payload, 'bot:89001'),
    ) as { bot_token: string; rotate_token: string };
    expect(decrypted).toEqual(bodyB);

    // Also verify a late FAILED request cannot clear a newer active in_flight lease (lease_id guard)
    const lateFailStarted = createDeferred<void>();
    const lateFailRelease = createDeferred<Response>();
    const newerInFlightStarted = createDeferred<void>();
    const newerInFlightRelease = createDeferred<Response>();
    let phase2Calls = 0;

    // Ack B first and clear cooldown
    await h.post('/tg/token/ack', { bot_user_id: 89001 }, { Authorization: `Bearer ${bodyB.rotate_token}` });
    h.advanceTime(61);

    h.setOnTelegramCall((method) => {
      if (method !== 'replaceManagedBotToken') return undefined;
      phase2Calls += 1;
      if (phase2Calls === 1) {
        lateFailStarted.resolve();
        return lateFailRelease.promise;
      }
      newerInFlightStarted.resolve();
      return newerInFlightRelease.promise;
    });

    const slowFailReq = h.post(
      '/tg/token/replace',
      { bot_user_id: 89001 },
      { Authorization: `Bearer ${bodyB.rotate_token}` },
    );
    await lateFailStarted.promise;

    h.advanceTime(31);
    const newerReq = h.post(
      '/tg/token/replace',
      { bot_user_id: 89001 },
      { Authorization: `Bearer ${bodyB.rotate_token}` },
    );
    await newerInFlightStarted.promise;

    const activeLeaseBefore = h.db.raw
      .prepare(`SELECT state, lease_id FROM managed_bots WHERE bot_user_id = 89001`)
      .get() as { state: string; lease_id: string };
    expect(activeLeaseBefore.state).toBe('in_flight');
    expect(activeLeaseBefore.lease_id).toBeTruthy();

    // Slow request fails with 502 -> catch block MUST NOT release newerReq's lease
    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      lateFailRelease.resolve(
        new Response(JSON.stringify({ ok: false, error_code: 502, description: 'Bad Gateway' }), {
          status: 502,
        }),
      );
      expect((await slowFailReq).status).toBe(502);
    } finally {
      errSpy.mockRestore();
    }

    const activeLeaseAfter = h.db.raw
      .prepare(`SELECT state, lease_id FROM managed_bots WHERE bot_user_id = 89001`)
      .get() as { state: string; lease_id: string };
    expect(activeLeaseAfter).toEqual(activeLeaseBefore);

    newerInFlightRelease.resolve(
      new Response(JSON.stringify({ ok: true, result: '555000111:AA_NEWER_SUCCEEDED' }), {
        status: 200,
      }),
    );
    const newerRes = await newerReq;
    expect(newerRes.status).toBe(200);
    expect(((await newerRes.json()) as { bot_token: string }).bot_token).toBe('555000111:AA_NEWER_SUCCEEDED');
  });

  it('callTelegram_aborts_on_timeout_and_never_leaks_bot_token', async () => {
    const secretToken = '777888999:AA_SUPER_SECRET_BOT_TOKEN_DO_NOT_LEAK';

    // 1. Timeout via AbortSignal.timeout
    let capturedSignal: AbortSignal | undefined;
    const hangingFetch: FetchFn = (_input, init) =>
      new Promise<Response>((_resolve, reject) => {
        capturedSignal = init?.signal ?? undefined;
        init?.signal?.addEventListener('abort', () => {
          // Simulate a runtime error that naively embeds the full URL with bot token
          reject(
            new DOMException(
              `Request timed out for https://api.telegram.org/bot${secretToken}/replaceManagedBotToken`,
              'TimeoutError',
            ),
          );
        });
      });

    let timeoutErr: unknown;
    try {
      await callTelegram(secretToken, 'replaceManagedBotToken', { user_id: 123 }, hangingFetch, {
        timeoutMs: 25,
      });
    } catch (e) {
      timeoutErr = e;
    }

    expect(capturedSignal).toBeInstanceOf(AbortSignal);
    expect(capturedSignal?.aborted).toBe(true);
    expect(timeoutErr).toBeInstanceOf(TelegramApiError);
    const tErr = timeoutErr as TelegramApiError;
    expect(tErr.status).toBe(504);
    expect(tErr.method).toBe('replaceManagedBotToken');
    expect(tErr.message).not.toContain(secretToken);
    expect(tErr.message).not.toContain('api.telegram.org');
    expect((tErr as { cause?: unknown }).cause).toBeUndefined();

    // 2. Raw network error containing URL + botToken -> sanitized 502 with zero leak
    const throwingFetch: FetchFn = async () => {
      throw new TypeError(
        `fetch failed: https://api.telegram.org/bot${secretToken}/getManagedBotToken ECONNRESET`,
      );
    };

    let netErr: unknown;
    try {
      await getManagedBotToken(secretToken, 123, throwingFetch);
    } catch (e) {
      netErr = e;
    }
    expect(netErr).toBeInstanceOf(TelegramApiError);
    const nErr = netErr as TelegramApiError;
    expect(nErr.status).toBe(502);
    expect(nErr.message).not.toContain(secretToken);
    expect(nErr.message).not.toContain('api.telegram.org');
    expect((nErr as { cause?: unknown }).cause).toBeUndefined();

    // 3. Caller signal combined via AbortSignal.any
    const callerAc = new AbortController();
    const callerAbortFetch: FetchFn = (_input, init) =>
      new Promise<Response>((_resolve, reject) => {
        init?.signal?.addEventListener('abort', () => {
          reject(new DOMException(`aborted ${secretToken}`, 'AbortError'));
        });
        callerAc.abort();
      });

    let callerErr: unknown;
    try {
      await replaceManagedBotToken(secretToken, 123, callerAbortFetch, {
        timeoutMs: 10_000,
        signal: callerAc.signal,
      });
    } catch (e) {
      callerErr = e;
    }
    expect(callerErr).toBeInstanceOf(TelegramApiError);
    expect((callerErr as TelegramApiError).status).toBe(504);
    expect((callerErr as TelegramApiError).message).not.toContain(secretToken);
  });

  it('concurrent_rotate_with_revoked_T1_after_T2_promotion_gets_401', async () => {
    const h = makeHarness();
    const { rotateToken: t1 } = await seedPairedBot(h, 7102, 89002);

    // Rotate T1 -> T2 (un-acked)
    const rot1 = (await (
      await h.post('/tg/token/replace', { bot_user_id: 89002 }, { Authorization: `Bearer ${t1}` })
    ).json()) as { rotate_token: string };
    const t2 = rot1.rotate_token;

    // Expire delivery window so T1 would attempt Step 4 (not Step 2 redelivery)
    h.advanceTime(301);
    h.tgCalls.length = 0;

    // Deterministically pause Request A (using revoked T1) right BEFORE Step 4 lease UPDATE,
    // after it already passed Step 1 SELECT + auth check!
    const t1ReachedStep4 = createDeferred<void>();
    const releaseT1Step4 = createDeferred<void>();
    let pausedOnce = false;

    h.db.beforeQuery = async (sql, op) => {
      if (!pausedOnce && op === 'run' && sql.includes(`SET state = 'in_flight'`)) {
        pausedOnce = true;
        t1ReachedStep4.resolve();
        await releaseT1Step4.promise;
      }
    };

    const reqT1 = h.post(
      '/tg/token/replace',
      { bot_user_id: 89002 },
      { Authorization: `Bearer ${t1}` },
    );
    await t1ReachedStep4.promise;

    // While T1 is paused before Step 4, T2 promotes itself via /tg/token/ack
    h.db.beforeQuery = undefined;
    const ackT2 = await h.post(
      '/tg/token/ack',
      { bot_user_id: 89002 },
      { Authorization: `Bearer ${t2}` },
    );
    expect(ackT2.status).toBe(200);

    // Resume T1 -> Step 4 WHERE rotate_token_hash = H(T1) fails -> Step 5 returns 401 with 0 Telegram calls
    releaseT1Step4.resolve();
    const resT1 = await reqT1;
    expect(resT1.status).toBe(401);
    expect(h.tgCalls).toHaveLength(0);
  });

  it('unauthenticated_token_ack_causes_zero_d1_writes_and_returns_401', async () => {
    const h = makeHarness();
    await seedPairedBot(h, 7103, 89003);

    h.db.resetCounters();

    // 1. Missing Authorization header -> 401, 0 reads, 0 writes
    const rMissing = await h.post('/tg/token/ack', { bot_user_id: 89003 });
    expect(rMissing.status).toBe(401);
    expect(h.db.reads).toBe(0);
    expect(h.db.writes).toBe(0);

    // 2. Existing bot_user_id with wrong Bearer -> 401, 0 writes
    const rWrong = await h.post(
      '/tg/token/ack',
      { bot_user_id: 89003 },
      { Authorization: 'Bearer wrong_token_value' },
    );
    expect(rWrong.status).toBe(401);
    expect(h.db.writes).toBe(0);

    // 3. Non-existent bot_user_id with any Bearer -> uniform 401 (NO 404 enumeration oracle!), 0 writes
    const rUnknown = await h.post(
      '/tg/token/ack',
      { bot_user_id: 9999999 },
      { Authorization: 'Bearer wrong_token_value' },
    );
    expect(rUnknown.status).toBe(401);
    expect(h.db.writes).toBe(0);
  });

  it('ack_endpoints_enforced_by_RL_ACK', async () => {
    const h = makeHarness({ ackLimit: 2 });
    const s = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };

    const r1 = await h.post(
      '/tg/pair/ack',
      { nonce: s.nonce },
      { Authorization: 'Bearer wrong_secret' },
    );
    expect(r1.status).toBe(401);

    const r2 = await h.post(
      '/tg/token/ack',
      { bot_user_id: 89004 },
      { Authorization: 'Bearer wrong_token' },
    );
    expect(r2.status).toBe(401);

    // 3rd call across ack endpoints from same IP hits RL_ACK -> 429
    const r3 = await h.post(
      '/tg/pair/ack',
      { nonce: s.nonce },
      { Authorization: `Bearer ${s.secret}` },
    );
    expect(r3.status).toBe(429);
    expect(r3.headers.get('Retry-After')).toBe('60');

    const r4 = await h.post(
      '/tg/token/ack',
      { bot_user_id: 89004 },
      { Authorization: 'Bearer wrong_token' },
    );
    expect(r4.status).toBe(429);
    expect(h.rlAck.keys).toEqual([
      'ip:198.51.100.10',
      'ip:198.51.100.10',
      'ip:198.51.100.10',
      'ip:198.51.100.10',
    ]);
  });

  it('pair_ack_wrong_secret_returns_401_and_does_not_delete', async () => {
    const h = makeHarness();
    const s = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };

    h.db.resetCounters();
    const wrongAck = await h.post(
      '/tg/pair/ack',
      { nonce: s.nonce },
      { Authorization: 'Bearer completely_wrong_secret' },
    );
    expect(wrongAck.status).toBe(401);
    expect(h.db.writes).toBe(0);

    // Non-existent valid-hex nonce also returns uniform 401 with 0 writes
    const missingAck = await h.post(
      '/tg/pair/ack',
      { nonce: '0123456789abcdef0123456789abcdef' },
      { Authorization: 'Bearer completely_wrong_secret' },
    );
    expect(missingAck.status).toBe(401);
    expect(h.db.writes).toBe(0);

    // Original pairing session is completely intact and still pollable
    const poll = await h.post(
      '/tg/pair/poll',
      { nonce: s.nonce },
      { Authorization: `Bearer ${s.secret}` },
    );
    expect(poll.status).toBe(200);
    expect(await poll.json()).toEqual({ status: 'awaiting_start' });
  });

  it('oversized_body_over_4kb_or_64kb_returns_413_before_json_parse', async () => {
    const h = makeHarness();
    const enc = new TextEncoder();
    h.db.resetCounters();

    // 1. Chunked ReadableStream (no Content-Length) with 4097 bytes of INVALID JSON on client routes -> 413 (proves rejected BEFORE JSON.parse)
    const clientRoutes = ['/tg/pair/poll', '/tg/pair/ack', '/tg/token/replace', '/tg/token/ack'];
    for (const path of clientRoutes) {
      const stream = makeChunkedStream([
        enc.encode('not-json-'.repeat(256)), // 2304 bytes
        enc.encode('x'.repeat(1793)), // +1793 = 4097 bytes (> 4096)
      ]);
      const req = new Request(`https://tg.haramlite.com${path}`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'CF-Connecting-IP': '198.51.100.20',
          Authorization: 'Bearer dummy_bearer',
        },
        body: stream,
        duplex: 'half',
      } as RequestInit);
      const res = await h.handler.fetch(req, h.env);
      expect(res.status).toBe(413);
      expect(await res.json()).toEqual({ error: 'payload_too_large' });
    }

    // 2. Exactly 4096 bytes of valid JSON on client route is accepted by body cap (reaches nonce validation -> 400, not 413)
    const prefix = '{"nonce":"bad","pad":"';
    const suffix = '"}';
    const exact4kb = `${prefix}${'a'.repeat(4096 - prefix.length - suffix.length)}${suffix}`;
    expect(enc.encode(exact4kb).byteLength).toBe(4096);
    const exactRes = await h.handler.fetch(
      new Request('https://tg.haramlite.com/tg/pair/poll', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'CF-Connecting-IP': '198.51.100.21',
          Authorization: 'Bearer dummy_bearer',
        },
        body: exact4kb,
      }),
      h.env,
    );
    expect(exactRes.status).toBe(400);

    // 3. Chunked ReadableStream > 65536 bytes of INVALID JSON on /tg/webhook -> 413 before JSON.parse
    const webhookStream = makeChunkedStream([
      enc.encode('z'.repeat(32768)),
      enc.encode('z'.repeat(32769)), // 65537 bytes
    ]);
    const whOverRes = await h.handler.fetch(
      new Request('https://tg.haramlite.com/tg/webhook', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'X-Telegram-Bot-Api-Secret-Token': TEST_WEBHOOK_SECRET,
        },
        body: webhookStream,
        duplex: 'half',
      } as RequestInit),
      h.env,
    );
    expect(whOverRes.status).toBe(413);
    expect(await whOverRes.json()).toEqual({ error: 'payload_too_large' });

    // 4. Content-Length fast-path > 4096 -> 413
    const clFastRes = await h.handler.fetch(
      new Request('https://tg.haramlite.com/tg/pair/poll', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'Content-Length': '999999',
          'CF-Connecting-IP': '198.51.100.22',
          Authorization: 'Bearer dummy_bearer',
        },
        body: '{}',
      }),
      h.env,
    );
    expect(clFastRes.status).toBe(413);

    expect(h.db.reads).toBe(0);
    expect(h.db.writes).toBe(0);
  });

  it('expired_pending_during_getManagedBotToken_does_not_overwrite_rotate_token_hash', async () => {
    const h = makeHarness();
    const { rotateToken: t1 } = await seedPairedBot(h, 7105, 89005);
    const originalHash = await sha256Hex(t1);

    // Owner 7105 starts a re-pair session s2
    const s2 = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };
    await h.webhook({
      update_id: 10,
      message: {
        from: { id: 7105, is_bot: false },
        chat: { id: 7105, type: 'private' },
        text: `/start pair_${s2.nonce}`,
      },
    });

    // Pause inside getManagedBotToken while Update.managed_bot is running
    const tokenFetchStarted = createDeferred<void>();
    const releaseTokenFetch = createDeferred<Response>();
    h.setOnTelegramCall((method) => {
      if (method !== 'getManagedBotToken') return undefined;
      tokenFetchStarted.resolve();
      return releaseTokenFetch.promise;
    });

    const whPromise = h.webhook({
      update_id: 11,
      managed_bot: { user: { id: 7105 }, bot: { id: 89005 } },
    });
    await tokenFetchStarted.promise;

    // Pending session expires while getManagedBotToken is in flight!
    h.advanceTime(301);

    releaseTokenFetch.resolve(
      new Response(JSON.stringify({ ok: true, result: '555000111:AA_SHOULD_NOT_OVERWRITE' }), {
        status: 200,
      }),
    );
    const whRes = await whPromise;
    expect(whRes.status).toBe(200);

    // managed_bots.rotate_token_hash MUST remain completely untouched!
    const botRow = h.db.raw
      .prepare(`SELECT rotate_token_hash FROM managed_bots WHERE bot_user_id = 89005`)
      .get() as { rotate_token_hash: string };
    expect(botRow.rotate_token_hash).toBe(originalHash);

    // Existing client holding T1 continues to authenticate cleanly
    const ackWithT1 = await h.post(
      '/tg/token/ack',
      { bot_user_id: 89005 },
      { Authorization: `Bearer ${t1}` },
    );
    expect(ackWithT1.status).toBe(200);
  });

  it('webhook_retry_after_telegram_5xx_preserves_pending_session', async () => {
    const h = makeHarness();
    const s1 = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };

    // 1. First /start delivery fails at sendManagedBotRequest with Telegram 502 -> returns 500
    let failSendOnce = true;
    h.setOnTelegramCall((method) => {
      if (method === 'sendMessage' && failSendOnce) {
        failSendOnce = false;
        return new Response(
          JSON.stringify({ ok: false, error_code: 502, description: 'Bad Gateway' }),
          { status: 502 },
        );
      }
      return undefined;
    });

    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const firstAttempt = await h.webhook({
        update_id: 200,
        message: {
          from: { id: 7106, is_bot: false },
          chat: { id: 7106, type: 'private' },
          text: `/start pair_${s1.nonce}`,
        },
      });
      expect(firstAttempt.status).toBe(500);
    } finally {
      errSpy.mockRestore();
    }

    // Session MUST still be pending (not deleted!)
    const pollMid = await h.post(
      '/tg/pair/poll',
      { nonce: s1.nonce },
      { Authorization: `Bearer ${s1.secret}` },
    );
    expect(pollMid.status).toBe(200);
    expect(await pollMid.json()).toEqual({ status: 'pending' });

    // 2. Telegram retries the exact same /start webhook -> treated idempotently, succeeds with 200 & keeps pending!
    const retryAttempt = await h.webhook({
      update_id: 200,
      message: {
        from: { id: 7106, is_bot: false },
        chat: { id: 7106, type: 'private' },
        text: `/start pair_${s1.nonce}`,
      },
    });
    expect(retryAttempt.status).toBe(200);

    const pollAfterRetry = await h.post(
      '/tg/pair/poll',
      { nonce: s1.nonce },
      { Authorization: `Bearer ${s1.secret}` },
    );
    expect(pollAfterRetry.status).toBe(200);
    expect(await pollAfterRetry.json()).toEqual({ status: 'pending' });

    // 3. Old/nonexistent /start link MUST NOT delete the user's active pending session s1
    await h.webhook({
      update_id: 201,
      message: {
        from: { id: 7106, is_bot: false },
        chat: { id: 7106, type: 'private' },
        text: '/start pair_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
      },
    });
    const pollStillPending = await h.post(
      '/tg/pair/poll',
      { nonce: s1.nonce },
      { Authorization: `Bearer ${s1.secret}` },
    );
    expect(pollStillPending.status).toBe(200);
    expect(await pollStillPending.json()).toEqual({ status: 'pending' });

    // 4. getManagedBotToken 502 returns 500 and preserves pending session so Telegram retry succeeds!
    let failGetTokenOnce = true;
    h.setOnTelegramCall((method) => {
      if (method === 'getManagedBotToken' && failGetTokenOnce) {
        failGetTokenOnce = false;
        return new Response(
          JSON.stringify({ ok: false, error_code: 503, description: 'Service Unavailable' }),
          { status: 503 },
        );
      }
      return undefined;
    });

    const errSpy2 = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const mbFail = await h.webhook({
        update_id: 202,
        managed_bot: { user: { id: 7106 }, bot: { id: 89006 } },
      });
      expect(mbFail.status).toBe(500);
    } finally {
      errSpy2.mockRestore();
    }

    const mbRetry = await h.webhook({
      update_id: 202,
      managed_bot: { user: { id: 7106 }, bot: { id: 89006 } },
    });
    expect(mbRetry.status).toBe(200);
    const deliveredPoll = await h.post(
      '/tg/pair/poll',
      { nonce: s1.nonce },
      { Authorization: `Bearer ${s1.secret}` },
    );
    expect(deliveredPoll.status).toBe(200);
    expect(await deliveredPoll.json()).toMatchObject({ status: 'delivered', bot_user_id: 89006 });

    // 5. Permanent 4xx (e.g. 403 user blocked bot) on sendManagedBotRequest returns 200 to stop Telegram retries
    const s2 = (await (await h.post('/tg/pair/start')).json()) as { nonce: string };
    h.setOnTelegramCall((method) => {
      if (method === 'sendMessage') {
        return new Response(
          JSON.stringify({ ok: false, error_code: 403, description: 'Forbidden: bot was blocked by the user' }),
          { status: 403 },
        );
      }
      return undefined;
    });
    const blockedRes = await h.webhook({
      update_id: 203,
      message: {
        from: { id: 7107, is_bot: false },
        chat: { id: 7107, type: 'private' },
        text: `/start pair_${s2.nonce}`,
      },
    });
    expect(blockedRes.status).toBe(200);
  });

  it('ipv6_same_64_shares_rate_limit_bucket', async () => {
    const h = makeHarness({ startLimit: 2 });

    const r1 = await h.post('/tg/pair/start', undefined, {
      'CF-Connecting-IP': '2001:db8:85a3:0::1',
    });
    expect(r1.status).toBe(200);

    const r2 = await h.post('/tg/pair/start', undefined, {
      'CF-Connecting-IP': '2001:0DB8:85A3:0000:abcd:ef01:2345:6789',
    });
    expect(r2.status).toBe(200);

    // Third address inside the exact same /64 MUST hit the shared bucket -> 429
    const r3 = await h.post('/tg/pair/start', undefined, {
      'CF-Connecting-IP': '2001:db8:85a3::ffff',
    });
    expect(r3.status).toBe(429);
    expect(r3.headers.get('Retry-After')).toBe('60');

    // Different /64 gets an independent bucket -> 200
    const r4 = await h.post('/tg/pair/start', undefined, {
      'CF-Connecting-IP': '2001:db8:85a3:1::1',
    });
    expect(r4.status).toBe(200);

    expect(h.rlStart.keys).toEqual([
      'ip:2001:0db8:85a3:0000::/64',
      'ip:2001:0db8:85a3:0000::/64',
      'ip:2001:0db8:85a3:0000::/64',
      'ip:2001:0db8:85a3:0001::/64',
    ]);

    // Direct unit checks for normalizeIpRateLimitKey edge cases
    expect(normalizeIpRateLimitKey(null)).toBe('ip:unknown');
    expect(normalizeIpRateLimitKey('198.51.100.10')).toBe('ip:198.51.100.10');
    expect(normalizeIpRateLimitKey('::ffff:198.51.100.10')).toBe('ip:198.51.100.10');
    expect(normalizeIpRateLimitKey('::ffff:198.51.100.11')).toBe('ip:198.51.100.11');
    expect(normalizeIpRateLimitKey('[fe80::1%eth0]')).toBe('ip:fe80:0000:0000:0000::/64');
  });

  it('enforces secondary bot:<bot_user_id> rate limit key on /tg/token/replace across distinct client IPs', async () => {
    const h = makeHarness({ replaceLimit: 2 });

    const r1 = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89050 },
      { Authorization: 'Bearer tok', 'CF-Connecting-IP': '198.51.100.1' },
    );
    expect(r1.status).toBe(404);

    const r2 = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89050 },
      { Authorization: 'Bearer tok', 'CF-Connecting-IP': '198.51.100.2' },
    );
    expect(r2.status).toBe(404);

    // 3rd call for same bot_user_id from a brand-new IP is blocked by bot:89050
    const r3 = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89050 },
      { Authorization: 'Bearer tok', 'CF-Connecting-IP': '198.51.100.3' },
    );
    expect(r3.status).toBe(429);
    expect(r3.headers.get('Retry-After')).toBe('60');

    // Different bot_user_id from a fresh IP still succeeds past rate limit
    const rOther = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89051 },
      { Authorization: 'Bearer tok', 'CF-Connecting-IP': '198.51.100.4' },
    );
    expect(rOther.status).toBe(404);
    expect(h.rlReplace.counts.get('bot:89050')).toBe(3);
    expect(h.rlReplace.counts.get('bot:89051')).toBe(1);
  });

  it('re-delivers idempotently in Step 5 when a concurrent rotation finishes just before Step 4', async () => {
    const h = makeHarness();
    const { rotateToken: t1 } = await seedPairedBot(h, 7108, 89008);

    // Pause Request B right before Step 4 while Request A completes the rotation to state='delivered'
    const bReachedStep4 = createDeferred<void>();
    const releaseBStep4 = createDeferred<void>();
    let pausedOnce = false;

    h.db.beforeQuery = async (sql, op) => {
      if (!pausedOnce && op === 'run' && sql.includes(`SET state = 'in_flight'`)) {
        pausedOnce = true;
        bReachedStep4.resolve();
        await releaseBStep4.promise;
      }
    };

    const reqB = h.post(
      '/tg/token/replace',
      { bot_user_id: 89008 },
      { Authorization: `Bearer ${t1}` },
    );
    await bReachedStep4.promise;

    h.db.beforeQuery = undefined;
    h.setNextReplaceToken('555000111:AA_CONCURRENT_DELIVERED');
    const resA = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89008 },
      { Authorization: `Bearer ${t1}` },
    );
    expect(resA.status).toBe(200);
    const bodyA = (await resA.json()) as { bot_token: string; rotate_token: string };

    // Release Request B -> Step 4 misses, Step 5 sees delivered within window -> idempotent 200 with exact same payload!
    releaseBStep4.resolve();
    const resB = await reqB;
    expect(resB.status).toBe(200);
    expect(await resB.json()).toEqual(bodyA);
  });

  it('ignores Update.managed_bot side-effect from an actively rotating bot without clobbering a pending pairing session', async () => {
    const h = makeHarness();
    const { rotateToken: t1 } = await seedPairedBot(h, 7109, 89009);

    // Trigger rotation on Bot A (89009) -> now state='delivered' with active delivery_expires_at
    const rot = await h.post(
      '/tg/token/replace',
      { bot_user_id: 89009 },
      { Authorization: `Bearer ${t1}` },
    );
    expect(rot.status).toBe(200);

    // Owner 7109 starts pairing a brand new Bot B
    const sB = (await (await h.post('/tg/pair/start')).json()) as {
      nonce: string;
      secret: string;
    };
    await h.webhook({
      update_id: 300,
      message: {
        from: { id: 7109, is_bot: false },
        chat: { id: 7109, type: 'private' },
        text: `/start pair_${sB.nonce}`,
      },
    });

    // Telegram delivers Update.managed_bot for Bot A (rotation side-effect)
    h.tgCalls.length = 0;
    const whSideEffect = await h.webhook({
      update_id: 301,
      managed_bot: { user: { id: 7109 }, bot: { id: 89009 } },
    });
    expect(whSideEffect.status).toBe(200);
    expect(h.tgCalls).toHaveLength(0);

    // Pending session for Bot B MUST still be pending (NOT hijacked by Bot A!)
    const pollB = await h.post(
      '/tg/pair/poll',
      { nonce: sB.nonce },
      { Authorization: `Bearer ${sB.secret}` },
    );
    expect(pollB.status).toBe(200);
    expect(await pollB.json()).toEqual({ status: 'pending' });
  });

  it('logs sanitized structured JSON on unhandled 500 errors without leaking error messages or tokens', async () => {
    const h = makeHarness();
    h.db.beforeQuery = () => {
      throw new Error(`D1 failure mentioning ${TEST_MANAGER_TOKEN} and ${TEST_ENC_KEY}`);
    };

    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const res = await h.post('/tg/pair/start');
      expect(res.status).toBe(500);
      expect(await res.json()).toEqual({ error: 'internal_error' });

      expect(errSpy).toHaveBeenCalledTimes(1);
      const rawLog = String(errSpy.mock.calls[0][0]);
      expect(rawLog).not.toContain(TEST_MANAGER_TOKEN);
      expect(rawLog).not.toContain(TEST_ENC_KEY);
      const parsedLog = JSON.parse(rawLog) as Record<string, unknown>;
      expect(parsedLog).toMatchObject({
        level: 'error',
        event: 'unhandled_fetch_error',
        method: 'POST',
        path: '/tg/pair/start',
        error_name: 'Error',
      });
    } finally {
      errSpy.mockRestore();
    }
  });
});

describe('crypto.ts unit tests', () => {
  it('computes RFC/NIST SHA-256 hex digests and constant-time equality accurately', async () => {
    expect(await sha256Hex('abc')).toBe(
      'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
    );
    expect(await constantTimeEqual('same-secret', 'same-secret')).toBe(true);
    expect(await constantTimeEqual('same-secret', 'same-secreT')).toBe(false);
    expect(await constantTimeEqual('short', 'much-longer-secret')).toBe(false);
    expect(await constantTimeEqual('', '')).toBe(true);
  });

  it('generates well-formed CSPRNG hex and unpadded base64url strings', () => {
    const h1 = randomHex(16);
    const h2 = randomHex(16);
    expect(h1).toMatch(/^[0-9a-f]{32}$/);
    expect(h2).toMatch(/^[0-9a-f]{32}$/);
    expect(h1).not.toBe(h2);

    const b1 = randomBase64Url(24);
    const b2 = randomBase64Url(24);
    expect(b1).toMatch(/^[A-Za-z0-9_-]{32}$/);
    expect(b1).not.toContain('=');
    expect(b1).not.toBe(b2);
  });

  it('uses fresh IVs and rejects tampered ciphertext, invalid formats, bad IVs, and wrong key lengths', async () => {
    const c1 = await encryptPayload(TEST_ENC_KEY, 'hello world', 'aad:1');
    const c2 = await encryptPayload(TEST_ENC_KEY, 'hello world', 'aad:1');
    expect(c1).not.toBe(c2);
    expect(await decryptPayload(TEST_ENC_KEY, c1, 'aad:1')).toBe('hello world');

    // Tampered ciphertext byte
    const parts = c1.split(':');
    const flipped = parts[2].slice(0, -1) + (parts[2].endsWith('A') ? 'B' : 'A');
    await expect(
      decryptPayload(TEST_ENC_KEY, `${parts[0]}:${parts[1]}:${flipped}`, 'aad:1'),
    ).rejects.toThrow();

    // Malformed format / bad IV / bad key length
    await expect(decryptPayload(TEST_ENC_KEY, 'v2:abc:def', 'aad:1')).rejects.toThrow(
      'Invalid sealed payload format',
    );
    await expect(decryptPayload(TEST_ENC_KEY, 'v1:AAAA:BBBB', 'aad:1')).rejects.toThrow(
      'Invalid AES-GCM IV length',
    );
    await expect(encryptPayload('c2hvcnQ=', 'hello', 'aad:1')).rejects.toThrow(
      '32 bytes',
    );
  });
});

describe('telegram.ts unit tests', () => {
  it('sends properly structured requests and handles API/JSON/empty-token errors without leaking tokens', async () => {
    const calls: Array<{ url: string; body: Record<string, unknown>; signal?: AbortSignal | null }> = [];
    const okFetch: FetchFn = async (input, init) => {
      calls.push({
        url: String(input),
        body: JSON.parse(String(init?.body ?? '{}')) as Record<string, unknown>,
        signal: init?.signal,
      });
      return new Response(JSON.stringify({ ok: true, result: { message_id: 7 } }), { status: 200 });
    };

    await sendManagedBotRequest(TEST_MANAGER_TOKEN, 12345, 99, okFetch);
    await sendPlainMessage(TEST_MANAGER_TOKEN, 12345, 'hello', true, okFetch);
    await sendPlainMessage(TEST_MANAGER_TOKEN, 12345, 'plain', false, okFetch);

    expect(calls).toHaveLength(3);
    expect(calls[0].signal).toBeInstanceOf(AbortSignal);
    expect(calls[0].body.chat_id).toBe(12345);
    expect(calls[1].body.reply_markup).toEqual({ remove_keyboard: true });
    expect(calls[2].body.reply_markup).toBeUndefined();

    // Invalid JSON response -> TelegramApiError
    const badJsonFetch: FetchFn = async () => new Response('<html>502</html>', { status: 502 });
    await expect(
      getManagedBotToken(TEST_MANAGER_TOKEN, 55, badJsonFetch),
    ).rejects.toMatchObject({ name: 'TelegramApiError', status: 502, method: 'getManagedBotToken' });

    // Empty token string -> TelegramApiError 502
    const emptyTokFetch: FetchFn = async () =>
      new Response(JSON.stringify({ ok: true, result: '' }), { status: 200 });
    await expect(
      replaceManagedBotToken(TEST_MANAGER_TOKEN, 55, emptyTokFetch),
    ).rejects.toMatchObject({ name: 'TelegramApiError', status: 502, method: 'replaceManagedBotToken' });

    // API error echoing botToken in description gets redacted
    const leakyDescFetch: FetchFn = async () =>
      new Response(
        JSON.stringify({
          ok: false,
          error_code: 400,
          description: `Bad Request for ${TEST_MANAGER_TOKEN}`,
        }),
        { status: 400 },
      );
    let leakyErr: unknown;
    try {
      await getManagedBotToken(TEST_MANAGER_TOKEN, 55, leakyDescFetch);
    } catch (e) {
      leakyErr = e;
    }
    expect(leakyErr).toBeInstanceOf(TelegramApiError);
    expect((leakyErr as TelegramApiError).status).toBe(400);
    expect((leakyErr as TelegramApiError).message).not.toContain(TEST_MANAGER_TOKEN);
    expect((leakyErr as TelegramApiError).message).toContain('[REDACTED]');
  });
});
