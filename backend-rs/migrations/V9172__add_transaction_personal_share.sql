-- Per-transaction personal share override (NULL inherits account ownership share)
-- and manual flag so automatic syncs (e.g. Tricount) never overwrite manual edits
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V19__add_transaction_personal_share.sql).
ALTER TABLE "transaction" ADD COLUMN IF NOT EXISTS personal_share_percent NUMERIC(7, 4);
ALTER TABLE "transaction" ADD COLUMN IF NOT EXISTS personal_share_manual BOOLEAN NOT NULL DEFAULT FALSE;
