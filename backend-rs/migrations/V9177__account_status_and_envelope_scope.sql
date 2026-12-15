-- Where an account is in its life, and one set of envelopes per budget scope.
ALTER TABLE account ADD COLUMN status VARCHAR(20) NOT NULL DEFAULT 'ACTIVE'
    CONSTRAINT ck_account_status CHECK (status IN ('ACTIVE', 'INACTIVE', 'CLOSED', 'ARCHIVED'));
ALTER TABLE account ADD COLUMN closed_at DATE;

ALTER TABLE budget ADD COLUMN scope VARCHAR(16) NOT NULL DEFAULT 'me'
    CONSTRAINT ck_budget_scope CHECK (scope IN ('me', 'joint', 'household'));
ALTER TABLE budget DROP CONSTRAINT budget_category_id_key;
ALTER TABLE budget ADD CONSTRAINT uk_budget_member_category_scope UNIQUE (member_id, category_id, scope);
CREATE INDEX idx_budget_category ON budget (category_id);
