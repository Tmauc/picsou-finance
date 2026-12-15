-- A Tricount expense paid in two parts (meal voucher + bank card) links both transactions:
-- matched_transaction_id is the voucher leg, split_transaction_id the bank leg.
ALTER TABLE tricount_entry
    ADD COLUMN split_transaction_id BIGINT REFERENCES "transaction"(id) ON DELETE SET NULL;

CREATE INDEX idx_tricount_entry_split_tx
    ON tricount_entry (split_transaction_id)
    WHERE split_transaction_id IS NOT NULL;
