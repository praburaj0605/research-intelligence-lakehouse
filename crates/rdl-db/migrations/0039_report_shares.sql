-- M6 (TD-067): share a final report beyond its project. A share is a link to
-- the frozen document only (never the live data), for either the whole
-- organisation (members sign in) or anyone with the link (only where the
-- deployment allows it). Links expire, can be revoked, and are stored as
-- SHA-256 only.
CREATE TABLE report_shares (
    id             uuid PRIMARY KEY,
    tenant_id      uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id     uuid NOT NULL,
    report_id      uuid NOT NULL,
    token_sha256   text NOT NULL UNIQUE CHECK (token_sha256 ~ '^[0-9a-f]{64}$'),
    audience       text NOT NULL CHECK (audience IN ('organisation', 'link')),
    created_by     uuid NOT NULL REFERENCES users (id),
    created_at     timestamptz NOT NULL DEFAULT now(),
    expires_at     timestamptz NOT NULL,
    revoked_at     timestamptz,
    view_count     integer NOT NULL DEFAULT 0,
    last_viewed_at timestamptz,
    FOREIGN KEY (tenant_id, report_id) REFERENCES reports (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    CHECK (expires_at > created_at AND expires_at <= created_at + interval '366 days')
);
CREATE INDEX report_shares_report ON report_shares (tenant_id, report_id);

ALTER TABLE report_shares ENABLE ROW LEVEL SECURITY;
ALTER TABLE report_shares FORCE ROW LEVEL SECURITY;
-- Seen and managed through the project, like the report itself.
CREATE POLICY report_shares_tenant ON report_shares
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON report_shares TO rdl_app;
CREATE TRIGGER report_shares_project_write BEFORE INSERT OR UPDATE ON report_shares
    FOR EACH ROW EXECUTE FUNCTION app_check_project_write('content');

-- Opening a share: the token is the only key. Returns the frozen document of
-- a final report while the share is live, and counts the view. Who may read
-- it (any signed-in member, or anyone) is decided by the caller from
-- `audience`; nothing else of the tenant is reachable this way.
-- `public_blocked` is checked at every view, not only when sharing: a table
-- the report read that is later labelled sensitive or restricted closes its
-- public links at once.
CREATE FUNCTION app_open_report_share(hash text)
    RETURNS TABLE (tenant_id uuid, report_id uuid, audience text, title text, frozen jsonb, document_sha256 text,
                   public_blocked boolean)
    LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp AS $$
    WITH s AS (
        UPDATE report_shares SET view_count = view_count + 1, last_viewed_at = now()
         WHERE token_sha256 = hash AND revoked_at IS NULL AND expires_at > now()
         RETURNING report_shares.tenant_id, report_shares.report_id, report_shares.audience
    )
    SELECT s.tenant_id, s.report_id, s.audience, r.title, r.frozen, r.document_sha256,
           EXISTS (SELECT 1 FROM dataset_tables t, jsonb_array_elements(r.frozen -> 'data_versions') v
                    WHERE t.tenant_id = r.tenant_id AND t.project_id = r.project_id
                      AND t.alias = v ->> 0 AND t.sensitivity IN ('sensitive', 'restricted'))
      FROM s JOIN reports r ON r.tenant_id = s.tenant_id AND r.id = s.report_id
     WHERE r.status = 'final' AND r.frozen IS NOT NULL
$$;
GRANT SELECT, UPDATE ON report_shares TO rdl_policy;
GRANT SELECT ON reports, dataset_tables TO rdl_policy;
ALTER FUNCTION app_open_report_share(text) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_open_report_share(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_open_report_share(text) TO rdl_app;
