-- Exclude budget-only accounts from net worth while keeping them in budget and transactions
-- (PostgreSQL V171__add_exclude_from_net_worth).
ALTER TABLE account ADD COLUMN exclude_from_net_worth INTEGER NOT NULL DEFAULT 0 CHECK (exclude_from_net_worth IN (0, 1));
