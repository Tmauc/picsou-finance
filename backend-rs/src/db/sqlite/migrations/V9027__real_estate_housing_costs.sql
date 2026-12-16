-- Persist annual property tax and monthly charges on real_estate_metadata
-- (PostgreSQL V9181__real_estate_housing_costs).
ALTER TABLE real_estate_metadata ADD COLUMN annual_property_tax TEXT
    CONSTRAINT ck_real_estate_metadata_annual_property_tax
        CHECK (annual_property_tax IS NULL OR dec_cmp(annual_property_tax, '0') >= 0);
ALTER TABLE real_estate_metadata ADD COLUMN monthly_charges TEXT
    CONSTRAINT ck_real_estate_metadata_monthly_charges
        CHECK (monthly_charges IS NULL OR dec_cmp(monthly_charges, '0') >= 0);
