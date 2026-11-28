-- EN-5.4 (TD-062): SCIM 2.0 user provisioning from Entra ID, Okta and others.
-- A token belongs to one organisation; only its SHA-256 is stored. A SCIM user
-- is an email address the identity provider manages: active ones are invited
-- (they join on first sign-in), deactivated or deleted ones lose their
-- membership at once. Roles keep coming from the SSO group mapping (TD-033).

CREATE TABLE scim_tokens (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    token_sha256 text NOT NULL UNIQUE CHECK (token_sha256 ~ '^[0-9a-f]{64}$'),
    created_by   uuid NOT NULL REFERENCES users (id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz
);
CREATE TABLE scim_users (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    user_name    text NOT NULL CHECK (char_length(user_name) BETWEEN 3 AND 320 AND user_name = lower(user_name)),
    external_id  text CHECK (char_length(external_id) <= 255),
    display_name text CHECK (char_length(display_name) <= 255),
    active       boolean NOT NULL DEFAULT true,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, user_name)
);
DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['scim_tokens', 'scim_users'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY %I ON %I USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id())', t || '_tenant', t);
    EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON %I TO rdl_app', t);
  END LOOP;
END $$;

-- The token is the only credential a SCIM request has, so finding its
-- organisation has to cross tenants: a narrow definer function returns the
-- tenant and the admin who created it, and records the use.
CREATE FUNCTION app_scim_token(hash text)
    RETURNS TABLE (tenant_id uuid, token_id uuid, created_by uuid)
    LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp AS $$
    UPDATE scim_tokens SET last_used_at = now()
     WHERE token_sha256 = hash
     RETURNING scim_tokens.tenant_id, scim_tokens.id, scim_tokens.created_by
$$;
GRANT SELECT, UPDATE ON scim_tokens TO rdl_policy;
ALTER FUNCTION app_scim_token(text) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_scim_token(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_scim_token(text) TO rdl_app;
