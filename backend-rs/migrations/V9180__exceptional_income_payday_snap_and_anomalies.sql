-- An income out of the ordinary, how early a salary may land and still count in the cycle it pays,
-- and the duplicates and unusual expenses a member said are legitimate
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V9026__exceptional_income_payday_snap_and_anomalies.sql).
ALTER TABLE "transaction" ADD COLUMN is_exceptional BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE budget_settings ADD COLUMN payday_snap_days SMALLINT NOT NULL DEFAULT 3
    CONSTRAINT ck_budget_settings_payday_snap_days CHECK (payday_snap_days BETWEEN 0 AND 7);

CREATE TABLE budget_anomaly_dismissal (
    id          BIGSERIAL    PRIMARY KEY,
    member_id   BIGINT       NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    kind        VARCHAR(24)  NOT NULL
        CONSTRAINT ck_budget_anomaly_dismissal_kind CHECK (kind IN ('DUPLICATE', 'OUTLIER')),
    fingerprint VARCHAR(128) NOT NULL,
    created_at  TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    CONSTRAINT uk_budget_anomaly_dismissal_member_id_kind_fingerprint UNIQUE (member_id, kind, fingerprint)
);
