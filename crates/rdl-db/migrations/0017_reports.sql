-- M6 (US-9.4, US-9.5): reports. A draft is an ordered list of blocks (text,
-- statistical runs, query runs, copilot answers). Finalizing freezes the
-- resolved document (every run's data, snapshots and hashes inlined) and
-- records its SHA-256, so a final report never changes.
CREATE TABLE reports (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id      uuid NOT NULL,
    created_by      uuid NOT NULL REFERENCES users (id),
    title           text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 300),
    template        text NOT NULL CHECK (template IN ('research_report', 'blank')),
    status          text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'final')),
    blocks          jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(blocks) = 'array' AND octet_length(blocks::text) <= 262144),
    frozen          jsonb,
    document_sha256 text CHECK (document_sha256 ~ '^[0-9a-f]{64}$'),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    finalized_at    timestamptz,
    CHECK ((status = 'final') = (frozen IS NOT NULL AND document_sha256 IS NOT NULL AND finalized_at IS NOT NULL)),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX reports_project ON reports (tenant_id, project_id, updated_at DESC, id DESC);

ALTER TABLE reports ENABLE ROW LEVEL SECURITY;
ALTER TABLE reports FORCE  ROW LEVEL SECURITY;
CREATE POLICY reports_tenant ON reports
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON reports TO rdl_app;
