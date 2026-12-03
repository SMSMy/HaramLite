-- HaramLite Managed Bots Broker — Cloudflare D1 Schema (PLAN-3.1 §10.3)

CREATE TABLE IF NOT EXISTS pair_sessions (
  nonce               TEXT PRIMARY KEY,
  secret_hash         TEXT NOT NULL,     -- SHA-256(secret)
  from_id             INTEGER,           -- Human owner user ID after /start
  state               TEXT NOT NULL,     -- 'awaiting_start' | 'pending' | 'delivered'
  encrypted_payload   TEXT,              -- AES-256-GCM({ bot_token, bot_user_id, owner_user_id, rotate_token }, AAD="pair:"+nonce)
  expires_at          INTEGER NOT NULL,  -- Session TTL (5 minutes)
  delivery_expires_at INTEGER            -- Payload pickup TTL (5 minutes after pairing)
);

-- Enforce at most one active pending pairing session per Telegram user at the DB level
CREATE UNIQUE INDEX IF NOT EXISTS idx_pair_active
  ON pair_sessions(from_id)
  WHERE from_id IS NOT NULL AND state = 'pending';

CREATE TABLE IF NOT EXISTS managed_bots (
  bot_user_id            INTEGER PRIMARY KEY,
  owner_user_id          INTEGER NOT NULL,
  rotate_token_hash      TEXT NOT NULL,   -- SHA-256 of currently accepted rotate token
  next_rotate_token_hash TEXT,            -- SHA-256 of newly issued un-acked rotate token (Dual-Slot)
  state                  TEXT NOT NULL,   -- 'idle' | 'in_flight' | 'delivered'
  in_flight_until        INTEGER,         -- Lease deadline (~30s) preventing permanent deadlock
  last_attempt_at        INTEGER NOT NULL DEFAULT 0,
  last_success_at        INTEGER NOT NULL DEFAULT 0,
  encrypted_payload      TEXT,            -- AES-256-GCM({ bot_token, rotate_token }, AAD="bot:"+bot_user_id)
  delivery_expires_at    INTEGER
);
