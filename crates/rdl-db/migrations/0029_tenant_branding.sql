-- TD-048: a workspace-wide brand colour, set by a workspace admin and shown to every member
-- in every theme. No row means the product default.
CREATE TABLE tenant_branding (
    tenant_id   uuid PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    brand_color text NOT NULL CHECK (brand_color ~ '^#[0-9a-f]{6}$'),
    updated_by  uuid REFERENCES users (id),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE tenant_branding ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenant_branding FORCE  ROW LEVEL SECURITY;
CREATE POLICY tenant_branding_tenant ON tenant_branding
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON tenant_branding TO rdl_app;
