-- Native Swile connector (PostgreSQL V175__create_swile_connector).
CREATE TABLE swile_connection (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    member_id INTEGER NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    account_id INTEGER REFERENCES account(id) ON DELETE SET NULL,
    auth_mode TEXT NOT NULL DEFAULT 'IMPORT' CHECK (auth_mode IN ('CREDENTIALS', 'TOKEN', 'IMPORT')),
    email TEXT,
    encrypted_session TEXT,
    last_balance_eur TEXT,
    last_synced_at TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    CONSTRAINT uk_swile_connection_member UNIQUE (member_id)
);

CREATE INDEX idx_swile_connection_account_id
    ON swile_connection (account_id)
    WHERE account_id IS NOT NULL;
