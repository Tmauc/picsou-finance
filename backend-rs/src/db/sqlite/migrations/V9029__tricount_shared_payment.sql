-- One bank transaction may pay several Tricount expenses
-- (PostgreSQL V9183__tricount_shared_payment).
-- SQLite cannot drop a constraint: the table is rebuilt with the same columns and rows.
CREATE TABLE tricount_entry_transaction_new (
    entry_id        INTEGER NOT NULL REFERENCES tricount_entry(id) ON DELETE CASCADE,
    transaction_id  INTEGER NOT NULL REFERENCES "transaction"(id) ON DELETE CASCADE,
    created_at      TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    category_taken  BOOLEAN NOT NULL DEFAULT FALSE,
    category_before INTEGER REFERENCES category(id) ON DELETE SET NULL,
    PRIMARY KEY (entry_id, transaction_id)
);

INSERT INTO tricount_entry_transaction_new
    (entry_id, transaction_id, created_at, category_taken, category_before)
SELECT entry_id, transaction_id, created_at, category_taken, category_before
FROM tricount_entry_transaction;

DROP TABLE tricount_entry_transaction;
ALTER TABLE tricount_entry_transaction_new RENAME TO tricount_entry_transaction;

CREATE INDEX idx_tricount_entry_transaction_transaction_id
    ON tricount_entry_transaction (transaction_id);
