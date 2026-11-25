-- Invitations (US-2.2, KI-009). Adding a member always creates an
-- invitation, so the API and the audit log look the same whether or not the
-- email belongs to an existing account. The invitee accepts automatically on
-- sign-in, and only with a *verified* email (set per transaction by the API
-- in app.user_email from a verified token).

CREATE FUNCTION app_user_email() RETURNS text
    LANGUAGE sql STABLE
    AS $$ SELECT lower(nullif(current_setting('app.user_email', true), '')) $$;

CREATE TABLE invitations (
    id          uuid PRIMARY KEY,
    tenant_id   uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    email       text NOT NULL CHECK (length(email) BETWEEN 3 AND 320 AND email = lower(email) AND position('@' in email) > 1),
    role        text NOT NULL CHECK (role IN ('tenant_admin', 'workspace_owner', 'project_owner',
                    'researcher', 'collaborator', 'data_steward', 'auditor', 'read_only')),
    invited_by  uuid NOT NULL REFERENCES users (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    accepted_at timestamptz,
    accepted_by uuid REFERENCES users (id)
);
CREATE UNIQUE INDEX invitations_one_pending ON invitations (tenant_id, email) WHERE accepted_at IS NULL;
CREATE INDEX invitations_by_email ON invitations (email) WHERE accepted_at IS NULL;

ALTER TABLE invitations ENABLE ROW LEVEL SECURITY;
ALTER TABLE invitations FORCE  ROW LEVEL SECURITY;
-- Tenant admins see their tenant's invitations; an invitee sees (and can
-- accept) only pending invitations addressed to their own verified email.
CREATE POLICY invitations_tenant ON invitations
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id());
CREATE POLICY invitations_invitee ON invitations
    USING (email = app_user_email() AND accepted_at IS NULL AND expires_at > now())
    WITH CHECK (email = app_user_email());

GRANT SELECT, INSERT, UPDATE ON invitations TO rdl_app;
GRANT EXECUTE ON FUNCTION app_user_email() TO rdl_app;
