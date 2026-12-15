-- The Swile wallets of the last sync, and how an envelope is followed
-- (PostgreSQL V9179__swile_wallets_and_envelope_kind).
ALTER TABLE swile_connection ADD COLUMN wallets_json TEXT;

ALTER TABLE budget ADD COLUMN kind TEXT NOT NULL DEFAULT 'FLEX' CHECK (kind IN ('FIXED', 'FLEX'));
ALTER TABLE budget ADD COLUMN rollover_enabled INTEGER NOT NULL DEFAULT 0 CHECK (rollover_enabled IN (0, 1));
