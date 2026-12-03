-- US-5.6 (TD-068): search datasets by meaning. One vector per table, made by
-- the tenant's AI provider from the table's metadata (never its values) and
-- kept with the model that made it and the hash of the text it was made
-- from, so a changed table or another model means a new vector. Vectors are
-- compared in the API; at pilot scale a few thousand tables per tenant need
-- no vector index.
CREATE TABLE dataset_table_embeddings (
    tenant_id   uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    table_id    uuid NOT NULL,
    project_id  uuid NOT NULL,
    model       text NOT NULL CHECK (char_length(model) BETWEEN 1 AND 200),
    text_sha256 text NOT NULL CHECK (text_sha256 ~ '^[0-9a-f]{64}$'),
    embedding   real[] NOT NULL CHECK (cardinality(embedding) BETWEEN 1 AND 8192),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, table_id),
    FOREIGN KEY (tenant_id, table_id) REFERENCES dataset_tables (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);

ALTER TABLE dataset_table_embeddings ENABLE ROW LEVEL SECURITY;
ALTER TABLE dataset_table_embeddings FORCE ROW LEVEL SECURITY;
-- Seen like the table: within the tenant and the projects the caller can see.
-- Anyone who can search may store a vector (it is derived from metadata they
-- can already read), so there is no project write check.
CREATE POLICY dataset_table_embeddings_tenant ON dataset_table_embeddings
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id() AND app_project_visible(project_id));
GRANT SELECT, INSERT, UPDATE, DELETE ON dataset_table_embeddings TO rdl_app;
