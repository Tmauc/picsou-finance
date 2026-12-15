-- Exclude budget-only accounts (e.g. Tricount, meal voucher cards) from net worth,
-- wealth history, allocation and family view while keeping them visible in transactions
-- and budget calculations (SQLite counterpart:
-- backend-rs/src/db/sqlite/migrations/V18__add_exclude_from_net_worth.sql).
ALTER TABLE account ADD COLUMN IF NOT EXISTS exclude_from_net_worth BOOLEAN NOT NULL DEFAULT FALSE;
