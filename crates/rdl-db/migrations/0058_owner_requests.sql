-- S2 / KI-049: once an organisation has two or more owners, making another
-- owner needs a second owner to confirm. The request lapses after 7 days.
CREATE TABLE owner_requests (
    tenant_id   uuid NOT NULL,
    user_id     uuid NOT NULL,
    proposed_by uuid NOT NULL REFERENCES users (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, user_id),
    FOREIGN KEY (tenant_id, user_id) REFERENCES memberships (tenant_id, user_id) ON DELETE CASCADE
);
ALTER TABLE owner_requests ENABLE ROW LEVEL SECURITY;
ALTER TABLE owner_requests FORCE ROW LEVEL SECURITY;
GRANT SELECT, INSERT, UPDATE, DELETE ON owner_requests TO rdl_app;
CREATE POLICY owner_requests_tenant ON owner_requests
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
SELECT grant_eraser_on_tenant_tables();
