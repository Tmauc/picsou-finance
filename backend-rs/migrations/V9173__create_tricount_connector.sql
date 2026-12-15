-- Native Tricount connector: shared expense registries linked by public key,
-- with 3-pass bank matching and co-payer budget synchronization
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V20__create_tricount_connector.sql).

CREATE TABLE IF NOT EXISTS tricount_connection (
    id                          BIGSERIAL     PRIMARY KEY,
    member_id                   BIGINT        NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    public_key                  VARCHAR(64)   NOT NULL,
    title                       VARCHAR(200)  NOT NULL,
    currency                    VARCHAR(10)   NOT NULL DEFAULT 'EUR',
    self_alias                  VARCHAR(120)  NOT NULL,
    budget_account_id           BIGINT        REFERENCES account(id) ON DELETE SET NULL,
    auto_neutralize_settlements BOOLEAN       NOT NULL DEFAULT TRUE,
    last_synced_at              TIMESTAMPTZ,
    created_at                  TIMESTAMPTZ   NOT NULL DEFAULT NOW(),
    updated_at                  TIMESTAMPTZ   NOT NULL DEFAULT NOW(),
    CONSTRAINT uk_tricount_connection_member_key UNIQUE (member_id, public_key)
);

CREATE INDEX IF NOT EXISTS idx_tricount_connection_member_id
    ON tricount_connection (member_id);

CREATE TABLE IF NOT EXISTS tricount_entry (
    id                     BIGSERIAL      PRIMARY KEY,
    connection_id          BIGINT         NOT NULL REFERENCES tricount_connection(id) ON DELETE CASCADE,
    external_uuid          VARCHAR(100)   NOT NULL,
    entry_date             DATE           NOT NULL,
    entry_type             VARCHAR(32)    NOT NULL,
    description            TEXT           NOT NULL,
    payer_name             VARCHAR(120)   NOT NULL,
    total_amount           NUMERIC(20, 8) NOT NULL,
    currency               VARCHAR(10)    NOT NULL DEFAULT 'EUR',
    self_share             NUMERIC(20, 8) NOT NULL,
    other_share            NUMERIC(20, 8) NOT NULL,
    match_status           VARCHAR(32)    NOT NULL
        CHECK (match_status IN (
            'MATCHED_EXACT',
            'MATCHED_FUZZY',
            'MATCHED_MANUAL',
            'IMPORTED_CO_PAYER',
            'NEEDS_REVIEW',
            'SETTLEMENT',
            'IGNORED'
        )),
    matched_transaction_id BIGINT         REFERENCES "transaction"(id) ON DELETE SET NULL,
    match_score            INTEGER,
    created_at             TIMESTAMPTZ    NOT NULL DEFAULT NOW(),
    updated_at             TIMESTAMPTZ    NOT NULL DEFAULT NOW(),
    CONSTRAINT uk_tricount_entry_conn_uuid UNIQUE (connection_id, external_uuid)
);

CREATE INDEX IF NOT EXISTS idx_tricount_entry_conn_status
    ON tricount_entry (connection_id, match_status);

CREATE INDEX IF NOT EXISTS idx_tricount_entry_matched_tx
    ON tricount_entry (matched_transaction_id)
    WHERE matched_transaction_id IS NOT NULL;
