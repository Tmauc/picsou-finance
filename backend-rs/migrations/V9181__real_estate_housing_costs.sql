-- Persist annual property tax and monthly charges on real_estate_metadata
-- (SQLite counterpart: backend-rs/src/db/sqlite/migrations/V9027__real_estate_housing_costs.sql).
ALTER TABLE real_estate_metadata
    ADD COLUMN IF NOT EXISTS annual_property_tax NUMERIC(20, 8)
        CONSTRAINT ck_real_estate_metadata_annual_property_tax
            CHECK (annual_property_tax IS NULL OR annual_property_tax >= 0),
    ADD COLUMN IF NOT EXISTS monthly_charges NUMERIC(20, 8)
        CONSTRAINT ck_real_estate_metadata_monthly_charges
            CHECK (monthly_charges IS NULL OR monthly_charges >= 0);
