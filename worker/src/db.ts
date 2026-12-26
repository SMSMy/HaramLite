import type { Env } from './http';

export interface PairSessionRow {
  nonce: string;
  secret_hash: string;
  from_id: number | null;
  state: string;
  encrypted_payload: string | null;
  expires_at: number;
  delivery_expires_at: number | null;
}

export interface ManagedBotRow {
  bot_user_id: number;
  owner_user_id: number;
  rotate_token_hash: string;
  next_rotate_token_hash: string | null;
  state: string;
  in_flight_until: number | null;
  lease_id: string | null;
  last_attempt_at: number;
  last_success_at: number;
  encrypted_payload: string | null;
  delivery_expires_at: number | null;
}

/** Periodic D1 cleanup: NEVER clears next_rotate_token_hash and NEVER calls Telegram. */
export async function runCleanup(env: Env, now: number): Promise<void> {
  await env.DB.batch([
    env.DB.prepare(
      `DELETE FROM pair_sessions
       WHERE (state != 'delivered' AND expires_at <= ?)
          OR (state = 'delivered' AND (delivery_expires_at IS NULL OR delivery_expires_at <= ?))`,
    ).bind(now, now),
    env.DB.prepare(
      `UPDATE managed_bots
       SET state = 'idle',
           encrypted_payload = NULL,
           delivery_expires_at = NULL,
           in_flight_until = NULL,
           lease_id = NULL
       WHERE state = 'delivered'
         AND (delivery_expires_at IS NULL OR delivery_expires_at <= ?)`,
    ).bind(now),
    env.DB.prepare(
      `UPDATE managed_bots
       SET state = 'idle',
           in_flight_until = NULL,
           lease_id = NULL
       WHERE state = 'in_flight'
         AND (in_flight_until IS NULL OR in_flight_until <= ?)`,
    ).bind(now),
  ]);
}
