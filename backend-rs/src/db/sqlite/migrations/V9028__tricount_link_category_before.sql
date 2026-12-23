-- What a linked Swile charge was categorized as before the link gave it the category of its
-- purchase (PostgreSQL V9182__tricount_link_category_before).
ALTER TABLE tricount_entry_transaction ADD COLUMN category_taken BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE tricount_entry_transaction ADD COLUMN category_before INTEGER
    REFERENCES category(id) ON DELETE SET NULL;
