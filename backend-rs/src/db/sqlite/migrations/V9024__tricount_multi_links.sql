-- A Tricount entry is paid by one or more transactions, and remembers the ones the member refused
-- (PostgreSQL V9178__tricount_multi_links).
-- tricount_entry.matched_transaction_id and split_transaction_id mirror the first two links.
CREATE TABLE tricount_entry_transaction (
    entry_id       INTEGER NOT NULL REFERENCES tricount_entry(id) ON DELETE CASCADE,
    transaction_id INTEGER NOT NULL REFERENCES "transaction"(id) ON DELETE CASCADE,
    created_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    PRIMARY KEY (entry_id, transaction_id),
    CONSTRAINT uk_tricount_entry_transaction_transaction_id UNIQUE (transaction_id)
);

INSERT INTO tricount_entry_transaction (entry_id, transaction_id, created_at)
SELECT id, matched_transaction_id, updated_at FROM tricount_entry
WHERE matched_transaction_id IS NOT NULL
ORDER BY id
ON CONFLICT DO NOTHING;

INSERT INTO tricount_entry_transaction (entry_id, transaction_id, created_at)
SELECT id, split_transaction_id, updated_at FROM tricount_entry
WHERE split_transaction_id IS NOT NULL
ORDER BY id
ON CONFLICT DO NOTHING;

-- The sync never links a refused pair again; a link made by hand forgets the refusal.
CREATE TABLE tricount_entry_rejection (
    entry_id       INTEGER NOT NULL REFERENCES tricount_entry(id) ON DELETE CASCADE,
    transaction_id INTEGER NOT NULL REFERENCES "transaction"(id) ON DELETE CASCADE,
    created_at     TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    PRIMARY KEY (entry_id, transaction_id)
);

CREATE INDEX idx_tricount_entry_rejection_transaction_id
    ON tricount_entry_rejection (transaction_id);
