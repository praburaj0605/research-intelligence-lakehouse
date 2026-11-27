-- US-3.3 (TD-043): documents (PDF, DOCX, PNG, JPEG, Markdown) are files of
-- a project like datasets: scanned, kept as uploaded in the raw zone, listed
-- and downloadable; they never become tables.
ALTER TABLE dataset_files DROP CONSTRAINT dataset_files_format_check;
ALTER TABLE dataset_files ADD CONSTRAINT dataset_files_format_check
    CHECK (format IN ('csv', 'json', 'ndjson', 'parquet', 'xlsx', 'pdf', 'docx', 'png', 'jpeg', 'markdown'));
ALTER TABLE dataset_files ADD COLUMN kind text NOT NULL DEFAULT 'dataset' CHECK (kind IN ('dataset', 'document'));
-- A ready document has its original and no Parquet copy; a ready dataset has both.
ALTER TABLE dataset_files ADD CONSTRAINT dataset_files_ready_shape CHECK (
    status <> 'ready' OR raw_key IS NOT NULL AND (kind = 'document') = (bronze_key IS NULL)
);
