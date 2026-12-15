-- Second leg of a Tricount expense paid in two parts (PostgreSQL V176__add_tricount_split_transaction).
ALTER TABLE tricount_entry
    ADD COLUMN split_transaction_id INTEGER REFERENCES "transaction"(id) ON DELETE SET NULL;

CREATE INDEX idx_tricount_entry_split_tx
    ON tricount_entry (split_transaction_id)
    WHERE split_transaction_id IS NOT NULL;
