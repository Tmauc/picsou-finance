-- Where an account is in its life, and one set of envelopes per budget scope
-- (PostgreSQL V9177__account_status_and_envelope_scope). SQLite cannot drop a UNIQUE constraint
-- in place, so the budget table is rebuilt with the same columns plus scope.
ALTER TABLE account ADD COLUMN status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'INACTIVE', 'CLOSED', 'ARCHIVED'));
ALTER TABLE account ADD COLUMN closed_at TEXT;

CREATE TABLE budget_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    member_id INTEGER NOT NULL,
    category_id INTEGER NOT NULL,
    monthly_limit TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    scope TEXT NOT NULL DEFAULT 'me' CHECK (scope IN ('me', 'joint', 'household')),
    CONSTRAINT uk_budget_member_category_scope UNIQUE (member_id, category_id, scope),
    CONSTRAINT budget_monthly_limit_check CHECK (dec_cmp(monthly_limit, '0') >= 0),
    CONSTRAINT budget_category_id_fkey FOREIGN KEY (category_id) REFERENCES category(id) ON DELETE CASCADE,
    CONSTRAINT budget_member_id_fkey FOREIGN KEY (member_id) REFERENCES family_member(id) ON DELETE CASCADE
);
INSERT INTO budget_new (id, member_id, category_id, monthly_limit, created_at, updated_at)
SELECT id, member_id, category_id, monthly_limit, created_at, updated_at FROM budget;
DROP TABLE budget;
ALTER TABLE budget_new RENAME TO budget;
CREATE INDEX idx_budget_member ON budget (member_id);
CREATE INDEX idx_budget_category ON budget (category_id);
