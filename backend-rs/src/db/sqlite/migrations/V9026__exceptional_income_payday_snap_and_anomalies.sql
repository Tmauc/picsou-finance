-- An income out of the ordinary, how early a salary may land and still count in the cycle it pays,
-- and the duplicates and unusual expenses a member said are legitimate
-- (PostgreSQL V9180__exceptional_income_payday_snap_and_anomalies).
ALTER TABLE "transaction" ADD COLUMN is_exceptional INTEGER NOT NULL DEFAULT 0 CHECK (is_exceptional IN (0, 1));

ALTER TABLE budget_settings ADD COLUMN payday_snap_days INTEGER NOT NULL DEFAULT 3
    CHECK (payday_snap_days BETWEEN 0 AND 7);

CREATE TABLE budget_anomaly_dismissal (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    member_id   INTEGER NOT NULL REFERENCES family_member(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL CHECK (kind IN ('DUPLICATE', 'OUTLIER')),
    fingerprint TEXT    NOT NULL,
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    CONSTRAINT uk_budget_anomaly_dismissal_member_id_kind_fingerprint UNIQUE (member_id, kind, fingerprint)
);
