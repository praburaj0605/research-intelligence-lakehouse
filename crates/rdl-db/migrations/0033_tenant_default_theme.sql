-- EN-6.2 (TD-060): a workspace-wide default theme next to the brand colour.
-- A row exists while either is set; people's own theme choice still wins.
ALTER TABLE tenant_branding ALTER COLUMN brand_color DROP NOT NULL;
ALTER TABLE tenant_branding ADD COLUMN default_theme text
    CHECK (default_theme IN ('ledger', 'console', 'atlas', 'blueprint', 'monolith'));
ALTER TABLE tenant_branding ADD CONSTRAINT tenant_branding_not_empty
    CHECK (brand_color IS NOT NULL OR default_theme IS NOT NULL);
