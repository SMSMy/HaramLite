import type { FetchFn } from './telegram';

export interface RateLimitBinding {
  limit(opts: { key: string }): Promise<{ success: boolean }>;
}

export interface Env {
  DB: D1Database;
  RL_START: RateLimitBinding;
  RL_POLL: RateLimitBinding;
  RL_REPLACE: RateLimitBinding;
  RL_ACK: RateLimitBinding;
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
  telegramTimeoutMs?: number;
}

export interface TelegramUpdate {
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

export type ReadJsonResult =
  | { ok: true; data: Record<string, unknown> }
  | { ok: false; status: 400 | 413 };

export const SESSION_TTL_SECS = 300;
export const DELIVERY_TTL_SECS = 300;
export const DEFAULT_COOLDOWN_SECS = 60;
export const DEFAULT_LEASE_SECS = 30;
export const CLIENT_MAX_BODY_BYTES = 4096;
export const WEBHOOK_MAX_BODY_BYTES = 65536;
export const MAX_WEBHOOK_SECRET_LEN = 256;
export const NONCE_RE = /^[0-9a-f]{32}$/;

const textDecoder = new TextDecoder();

export function logServerError(
  event: string,
  fields: Record<string, unknown> = {},
): void {
  console.error(
    JSON.stringify({
      level: 'error',
      event,
      ...fields,
    }),
  );
}

export function jsonResponse(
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

export function parseBearer(req: Request): string | null {
  const raw = req.headers.get('Authorization');
  if (!raw) return null;
  const match = /^Bearer\s+([^\s]+)$/.exec(raw.trim());
  if (!match) return null;
  const token = match[1];
  if (!token || token.length > 256) return null;
  return token;
}

export function parsePositiveInt(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isSafeInteger(v) || v <= 0) return null;
  return v;
}

export function parsePositiveConfigInt(
  raw: string | undefined,
  fallback: number,
): number {
  if (!raw) return fallback;
  const n = Number.parseInt(raw, 10);
  return Number.isSafeInteger(n) && n > 0 ? n : fallback;
}

/**
 * Normalizes a client IP into a rate-limit key.
 * - IPv6 addresses are collapsed to their canonical `/64` prefix (`ip:xxxx:xxxx:xxxx:xxxx::/64`)
 *   so rotating interface identifiers within a `/64` allocation share one bucket.
 * - IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) normalize to their IPv4 form so distinct IPv4s
 *   do not collide in `0000:0000:0000:0000::/64`.
 */
export function normalizeIpRateLimitKey(raw: string | null | undefined): string {
  let ip = (raw ?? '').trim().toLowerCase();
  if (!ip) return 'ip:unknown';

  if (ip.startsWith('[') && ip.endsWith(']')) {
    ip = ip.slice(1, -1);
  }
  const zoneIdx = ip.indexOf('%');
  if (zoneIdx !== -1) {
    ip = ip.slice(0, zoneIdx);
  }

  if (!ip.includes(':')) {
    return `ip:${ip}`;
  }

  // Handle embedded IPv4 tail (e.g. ::ffff:192.0.2.1 or 64:ff9b::192.0.2.1)
  let work = ip;
  const lastColon = work.lastIndexOf(':');
  const tail = work.slice(lastColon + 1);
  if (tail.includes('.')) {
    const octets = tail.split('.');
    if (
      octets.length !== 4 ||
      !octets.every(
        (o) => /^\d{1,3}$/.test(o) && Number(o) >= 0 && Number(o) <= 255,
      )
    ) {
      return `ip:${ip}`;
    }
    const n0 = Number(octets[0]);
    const n1 = Number(octets[1]);
    const n2 = Number(octets[2]);
    const n3 = Number(octets[3]);
    const hi = ((n0 << 8) | n1).toString(16);
    const lo = ((n2 << 8) | n3).toString(16);
    work = `${work.slice(0, lastColon + 1)}${hi}:${lo}`;
  }

  const halves = work.split('::');
  if (halves.length > 2) {
    return `ip:${ip}`;
  }

  const left = halves[0] ? halves[0].split(':') : [];
  const right = halves.length === 2 && halves[1] ? halves[1].split(':') : [];

  let groups: string[];
  if (halves.length === 2) {
    const missing = 8 - (left.length + right.length);
    if (missing < 0) return `ip:${ip}`;
    groups = [...left, ...Array<string>(missing).fill('0'), ...right];
  } else {
    if (left.length !== 8) return `ip:${ip}`;
    groups = left;
  }

  if (!groups.every((g) => /^[0-9a-f]{1,4}$/.test(g))) {
    return `ip:${ip}`;
  }

  const padded = groups.map((g) => g.padStart(4, '0'));

  // IPv4-mapped IPv6 (::ffff:0:0/96) -> IPv4 key
  if (
    padded[0] === '0000' &&
    padded[1] === '0000' &&
    padded[2] === '0000' &&
    padded[3] === '0000' &&
    padded[4] === '0000' &&
    padded[5] === 'ffff'
  ) {
    const hi = Number.parseInt(padded[6], 16);
    const lo = Number.parseInt(padded[7], 16);
    const ipv4 = `${(hi >> 8) & 0xff}.${hi & 0xff}.${(lo >> 8) & 0xff}.${lo & 0xff}`;
    return `ip:${ipv4}`;
  }

  return `ip:${padded[0]}:${padded[1]}:${padded[2]}:${padded[3]}::/64`;
}

export function getClientIpKey(req: Request): string {
  return normalizeIpRateLimitKey(req.headers.get('CF-Connecting-IP'));
}

export async function readJsonObject(
  req: Request,
  maxBytes: number,
): Promise<ReadJsonResult> {
  const clHeader = req.headers.get('Content-Length');
  if (clHeader !== null) {
    const cl = Number(clHeader.trim());
    if (Number.isFinite(cl) && cl > maxBytes) {
      await req.body?.cancel().catch(() => {});
      return { ok: false, status: 413 };
    }
  }

  if (!req.body) {
    return { ok: false, status: 400 };
  }

  const reader = req.body.getReader();
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value) {
        totalBytes += value.byteLength;
        if (totalBytes > maxBytes) {
          await reader.cancel().catch(() => {});
          return { ok: false, status: 413 };
        }
        chunks.push(value);
      }
    }
  } catch {
    return { ok: false, status: 400 };
  } finally {
    reader.releaseLock();
  }

  const merged = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }

  try {
    const parsed: unknown = JSON.parse(textDecoder.decode(merged));
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      return { ok: false, status: 400 };
    }
    return { ok: true, data: parsed as Record<string, unknown> };
  } catch {
    return { ok: false, status: 400 };
  }
}

export function bodyErrorResponse(status: 400 | 413): Response {
  return jsonResponse(
    { error: status === 413 ? 'payload_too_large' : 'bad_request' },
    status,
  );
}

export function requestIdFromNonce(nonce: string): number {
  const id = Number.parseInt(nonce.slice(0, 8), 16) | 0;
  return id === 0 ? 1 : id;
}

export function pairAad(nonce: string): string {
  return `pair:${nonce}`;
}

export function botAad(botUserId: number): string {
  return `bot:${botUserId}`;
}
