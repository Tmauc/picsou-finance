-- What a linked Swile charge was categorized as before the link gave it the category of its
-- purchase, so that unlinking gives it back
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V9028__tricount_link_category_before.sql).
ALTER TABLE tricount_entry_transaction
    ADD COLUMN category_taken  BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN category_before BIGINT REFERENCES category(id) ON DELETE SET NULL;
