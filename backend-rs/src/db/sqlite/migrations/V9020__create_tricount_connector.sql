-- Native Tricount connector (PostgreSQL V173__create_tricount_connector).
CREATE TABLE tricount_connection (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    member_id INTEGER NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    public_key TEXT NOT NULL,
    title TEXT NOT NULL,
    currency TEXT NOT NULL DEFAULT 'EUR',
    self_alias TEXT NOT NULL,
    budget_account_id INTEGER REFERENCES account(id) ON DELETE SET NULL,
    auto_neutralize_settlements INTEGER NOT NULL DEFAULT 1 CHECK (auto_neutralize_settlements IN (0, 1)),
    last_synced_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    CONSTRAINT uk_tricount_connection_member_key UNIQUE (member_id, public_key)
);

CREATE INDEX idx_tricount_connection_member_id
    ON tricount_connection (member_id);

CREATE TABLE tricount_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    connection_id INTEGER NOT NULL REFERENCES tricount_connection(id) ON DELETE CASCADE,
    external_uuid TEXT NOT NULL,
    entry_date TEXT NOT NULL,
    entry_type TEXT NOT NULL,
    description TEXT NOT NULL,
    payer_name TEXT NOT NULL,
    total_amount TEXT NOT NULL,
    currency TEXT NOT NULL DEFAULT 'EUR',
    self_share TEXT NOT NULL,
    other_share TEXT NOT NULL,
    match_status TEXT NOT NULL CHECK (match_status IN (
        'MATCHED_EXACT',
        'MATCHED_FUZZY',
        'MATCHED_MANUAL',
        'IMPORTED_CO_PAYER',
        'NEEDS_REVIEW',
        'SETTLEMENT',
        'IGNORED'
    )),
    matched_transaction_id INTEGER REFERENCES "transaction"(id) ON DELETE SET NULL,
    match_score INTEGER,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    CONSTRAINT uk_tricount_entry_conn_uuid UNIQUE (connection_id, external_uuid)
);

CREATE INDEX idx_tricount_entry_conn_status
    ON tricount_entry (connection_id, match_status);

CREATE INDEX idx_tricount_entry_matched_tx
    ON tricount_entry (matched_transaction_id)
    WHERE matched_transaction_id IS NOT NULL;
