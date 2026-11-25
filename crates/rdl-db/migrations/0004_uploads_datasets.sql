-- Uploads and source files (US-4.1, 4.2, 4.5, 4.7).
-- Resumable uploads: a session collects numbered parts (each stored and
-- checksummed separately, so a failed part is simply re-sent). Completing the
-- session assembles the parts into one immutable quarantine object, records a
-- dataset_file and enqueues an ingestion job.

CREATE TABLE upload_sessions (
    id             uuid PRIMARY KEY,
    tenant_id      uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id     uuid NOT NULL,
    actor_id       uuid NOT NULL REFERENCES users (id),
    original_name  text NOT NULL CHECK (length(original_name) BETWEEN 1 AND 255),
    file_name      text NOT NULL CHECK (file_name ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,199}$'),
    declared_size  bigint NOT NULL CHECK (declared_size > 0),
    status         text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'completed', 'aborted')),
    created_at     timestamptz NOT NULL DEFAULT now(),
    expires_at     timestamptz NOT NULL,
    completed_at   timestamptz,
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);

CREATE TABLE upload_parts (
    tenant_id   uuid NOT NULL,
    session_id  uuid NOT NULL,
    part_number integer NOT NULL CHECK (part_number BETWEEN 1 AND 10000),
    size        bigint NOT NULL CHECK (size > 0),
    sha256      text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (session_id, part_number),
    FOREIGN KEY (tenant_id, session_id) REFERENCES upload_sessions (tenant_id, id) ON DELETE CASCADE
);

CREATE TABLE dataset_files (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id       uuid NOT NULL,
    upload_id        uuid NOT NULL UNIQUE,
    original_name    text NOT NULL,
    file_name        text NOT NULL,
    format           text CHECK (format IN ('csv', 'json', 'ndjson', 'parquet', 'xlsx')),
    size             bigint NOT NULL,
    sha256           text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    quarantine_key   text NOT NULL,
    raw_key          text,
    bronze_key       text,
    status           text NOT NULL DEFAULT 'quarantined'
                     CHECK (status IN ('quarantined', 'processing', 'ready', 'rejected', 'failed')),
    rejection_reason text CHECK (length(rejection_reason) <= 1000),
    row_count        bigint,
    column_count     integer,
    schema           jsonb,
    ingest_job_id    uuid,
    created_by       uuid NOT NULL REFERENCES users (id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX dataset_files_project ON dataset_files (tenant_id, project_id, created_at DESC);

ALTER TABLE upload_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE upload_sessions FORCE  ROW LEVEL SECURITY;
ALTER TABLE upload_parts    ENABLE ROW LEVEL SECURITY;
ALTER TABLE upload_parts    FORCE  ROW LEVEL SECURITY;
ALTER TABLE dataset_files   ENABLE ROW LEVEL SECURITY;
ALTER TABLE dataset_files   FORCE  ROW LEVEL SECURITY;
CREATE POLICY upload_sessions_tenant ON upload_sessions USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
CREATE POLICY upload_parts_tenant    ON upload_parts    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
CREATE POLICY dataset_files_tenant   ON dataset_files   USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

GRANT SELECT, INSERT, UPDATE ON upload_sessions, upload_parts, dataset_files TO rdl_app;
