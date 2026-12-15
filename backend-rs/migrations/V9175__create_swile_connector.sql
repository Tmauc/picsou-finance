-- Native Swile connector: meal-voucher budget-only account sync via session token,
-- OAuth2 credentials, or JSON/CSV operation import
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V21__create_swile_connector.sql).

CREATE TABLE IF NOT EXISTS swile_connection (
    id                BIGSERIAL      PRIMARY KEY,
    member_id         BIGINT         NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    account_id        BIGINT         REFERENCES account(id) ON DELETE SET NULL,
    auth_mode         VARCHAR(24)    NOT NULL DEFAULT 'IMPORT'
        CHECK (auth_mode IN ('CREDENTIALS', 'TOKEN', 'IMPORT')),
    email             VARCHAR(255),
    encrypted_session TEXT,
    last_balance_eur  NUMERIC(20, 8),
    last_synced_at    TIMESTAMPTZ,
    last_error        TEXT,
    created_at        TIMESTAMPTZ    NOT NULL DEFAULT NOW(),
    updated_at        TIMESTAMPTZ    NOT NULL DEFAULT NOW(),
    CONSTRAINT uk_swile_connection_member UNIQUE (member_id)
);

CREATE INDEX IF NOT EXISTS idx_swile_connection_account_id
    ON swile_connection (account_id)
    WHERE account_id IS NOT NULL;
