-- Per-transaction personal share override and manual lock flag
-- (PostgreSQL V172__add_transaction_personal_share).
ALTER TABLE "transaction" ADD COLUMN personal_share_percent TEXT;
ALTER TABLE "transaction" ADD COLUMN personal_share_manual INTEGER NOT NULL DEFAULT 0 CHECK (personal_share_manual IN (0, 1));
