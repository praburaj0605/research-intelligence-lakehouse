-- US-10.1: sensitivity labels (doc 04 §6) and steward review. A table's label
-- drives policy: confidential+ exports are audited with the label, sensitive
-- and restricted data cannot be downloaded, restricted tables never reach an
-- AI model, and flagged sensitive columns are excluded from AI context and
-- from AI-proposed SQL (TD-031).
ALTER TABLE dataset_tables
    ADD COLUMN sensitivity text NOT NULL DEFAULT 'internal'
        CHECK (sensitivity IN ('public', 'internal', 'confidential', 'sensitive', 'restricted')),
    ADD COLUMN sensitive_columns text[] NOT NULL DEFAULT '{}' CHECK (cardinality(sensitive_columns) <= 500),
    ADD COLUMN classified_by uuid REFERENCES users (id),
    ADD COLUMN classified_at timestamptz,
    ADD COLUMN classification_note text NOT NULL DEFAULT '' CHECK (char_length(classification_note) <= 2000);
