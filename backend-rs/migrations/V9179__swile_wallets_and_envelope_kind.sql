-- The Swile wallets of the last sync, and how an envelope is followed
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V9025__swile_wallets_and_envelope_kind.sql).
ALTER TABLE swile_connection ADD COLUMN wallets_json TEXT;

ALTER TABLE budget ADD COLUMN kind VARCHAR(16) NOT NULL DEFAULT 'FLEX'
    CONSTRAINT ck_budget_kind CHECK (kind IN ('FIXED', 'FLEX'));
ALTER TABLE budget ADD COLUMN rollover_enabled BOOLEAN NOT NULL DEFAULT FALSE;
