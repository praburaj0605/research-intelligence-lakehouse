-- AM-3.3 / TD-085: SCIM Groups provision identity-provider teams. Their
-- memberships get their own source so the sign-in claim sync (source 'idp')
-- never removes what SCIM set, and SCIM never removes what a claim set.
ALTER TABLE team_members DROP CONSTRAINT team_members_source_check;
ALTER TABLE team_members ADD CONSTRAINT team_members_source_check CHECK (source IN ('manual', 'idp', 'scim'));

-- SCIM people exist as provisioning records (scim_users) before they sign in,
-- so a group's members are kept by SCIM user id and turned into team_members
-- (source 'scim') once the person has an organisation membership.
CREATE TABLE scim_group_members (
    tenant_id    uuid NOT NULL,
    team_id      uuid NOT NULL,
    scim_user_id uuid NOT NULL REFERENCES scim_users (id) ON DELETE CASCADE,
    PRIMARY KEY (tenant_id, team_id, scim_user_id),
    FOREIGN KEY (tenant_id, team_id) REFERENCES teams (tenant_id, id) ON DELETE CASCADE
);
ALTER TABLE scim_group_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE scim_group_members FORCE ROW LEVEL SECURITY;
CREATE POLICY scim_group_members_tenant ON scim_group_members
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON scim_group_members TO rdl_app;
SELECT grant_eraser_on_tenant_tables();
