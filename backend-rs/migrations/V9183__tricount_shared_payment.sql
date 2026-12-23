-- One bank transaction may pay several Tricount expenses
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V9029__tricount_shared_payment.sql).
-- Only relaxes a constraint: no row is rewritten.
ALTER TABLE tricount_entry_transaction
    DROP CONSTRAINT uk_tricount_entry_transaction_transaction_id;

CREATE INDEX idx_tricount_entry_transaction_transaction_id
    ON tricount_entry_transaction (transaction_id);
