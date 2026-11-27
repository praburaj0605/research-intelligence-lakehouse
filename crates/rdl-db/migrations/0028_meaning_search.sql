-- US-5.6 (TD-044): search datasets by what their columns mean. Each table
-- keeps the roles and units of its column meanings that were not rejected
-- (with the researchers' corrections), maintained with the suggestions in
-- the same transaction, and they join the search vector at the lowest weight.
ALTER TABLE dataset_tables ADD COLUMN meaning_terms text NOT NULL DEFAULT ''
    CHECK (char_length(meaning_terms) <= 8000);
DROP INDEX dataset_tables_search;
ALTER TABLE dataset_tables DROP COLUMN search;
ALTER TABLE dataset_tables ADD COLUMN search tsvector GENERATED ALWAYS AS (
    setweight(to_tsvector('simple', coalesce(title, '') || ' ' || replace(alias, '_', ' ')), 'A') ||
    setweight(to_tsvector('simple', rdl_tags_text(tags)), 'A') ||
    setweight(to_tsvector('simple', description), 'B') ||
    setweight(to_tsvector('simple', replace(column_names, '_', ' ')), 'C') ||
    setweight(to_tsvector('simple', meaning_terms), 'D')
) STORED;
CREATE INDEX dataset_tables_search ON dataset_tables USING gin (search);
