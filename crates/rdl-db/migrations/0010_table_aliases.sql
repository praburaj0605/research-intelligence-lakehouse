-- US-6.3: friendly SQL names for tables (`FROM visits` instead of the
-- catalog name). Unique per project; derived from the file name on create.
ALTER TABLE dataset_tables ADD COLUMN alias text;
UPDATE dataset_tables SET alias = table_name WHERE alias IS NULL;
ALTER TABLE dataset_tables ALTER COLUMN alias SET NOT NULL;
ALTER TABLE dataset_tables ADD CONSTRAINT dataset_tables_alias_format
    CHECK (alias ~ '^[a-z_][a-z0-9_]{0,62}$');
ALTER TABLE dataset_tables ADD CONSTRAINT dataset_tables_alias_unique UNIQUE (tenant_id, project_id, alias);
