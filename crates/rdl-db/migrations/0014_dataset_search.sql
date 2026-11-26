-- US-5.6: dataset metadata and search. Titles default to the file name;
-- column names are kept as text so one generated tsvector covers everything.
ALTER TABLE dataset_tables ADD COLUMN title text;
ALTER TABLE dataset_tables ADD COLUMN description text NOT NULL DEFAULT '' CHECK (char_length(description) <= 4000);
ALTER TABLE dataset_tables ADD COLUMN tags text[] NOT NULL DEFAULT '{}' CHECK (cardinality(tags) <= 20);
ALTER TABLE dataset_tables ADD COLUMN column_names text NOT NULL DEFAULT '';
UPDATE dataset_tables t SET title = f.original_name
  FROM dataset_files f WHERE f.tenant_id = t.tenant_id AND f.id = t.dataset_file_id;
UPDATE dataset_tables SET title = alias WHERE title IS NULL;
UPDATE dataset_tables SET column_names = coalesce(
  (SELECT string_agg(f->>'name', ' ') FROM jsonb_array_elements(schema->'fields') f), '');
ALTER TABLE dataset_tables ALTER COLUMN title SET NOT NULL;
ALTER TABLE dataset_tables ADD CONSTRAINT dataset_tables_title_len CHECK (char_length(title) BETWEEN 1 AND 300);
-- array_to_string is STABLE (locale-independent for text[] though), so wrap it
-- for use in a generated column.
CREATE FUNCTION rdl_tags_text(text[]) RETURNS text LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$ SELECT array_to_string($1, ' ') $$;
ALTER TABLE dataset_tables ADD COLUMN search tsvector GENERATED ALWAYS AS (
    setweight(to_tsvector('simple', coalesce(title, '') || ' ' || replace(alias, '_', ' ')), 'A') ||
    setweight(to_tsvector('simple', rdl_tags_text(tags)), 'A') ||
    setweight(to_tsvector('simple', description), 'B') ||
    setweight(to_tsvector('simple', replace(column_names, '_', ' ')), 'C')
) STORED;
CREATE INDEX dataset_tables_search ON dataset_tables USING gin (search);
