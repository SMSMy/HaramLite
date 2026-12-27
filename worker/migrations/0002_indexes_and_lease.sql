-- HaramLite Managed Bots Broker — Migration 0002: rotation lease ownership & cleanup indexes

ALTER TABLE managed_bots ADD COLUMN lease_id TEXT;

CREATE INDEX IF NOT EXISTS idx_pair_cleanup
  ON pair_sessions(state, expires_at, delivery_expires_at);

CREATE INDEX IF NOT EXISTS idx_managed_cleanup
  ON managed_bots(state, delivery_expires_at, in_flight_until);
