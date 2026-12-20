-- AM-4.4 / TD-084: layered policy. A platform rule applies to every
-- organisation and cannot be loosened by one; an organisation may be stricter
-- but never looser. Keys: export (false = no downloads anywhere), ai (false =
-- no copilot anywhere), mfa (true = every sign-in must carry MFA), retention
-- (largest archive_retention_days an organisation may choose).
CREATE TABLE platform_policy (
    key        text PRIMARY KEY CHECK (key IN ('export', 'ai', 'mfa', 'retention')),
    bool_value boolean,
    int_value  integer CHECK (int_value > 0),
    updated_by uuid REFERENCES users (id),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((key = 'retention' AND int_value IS NOT NULL AND bool_value IS NULL)
        OR (key <> 'retention' AND bool_value IS NOT NULL AND int_value IS NULL))
);
GRANT SELECT, INSERT, UPDATE, DELETE ON platform_policy TO rdl_policy;
ALTER TABLE tenants ADD COLUMN mfa_required boolean NOT NULL DEFAULT false;
GRANT UPDATE (mfa_required) ON tenants TO rdl_app;

CREATE FUNCTION app_platform_policy() RETURNS TABLE (key text, bool_value boolean, int_value integer)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$ SELECT key, bool_value, int_value FROM platform_policy $$;
ALTER FUNCTION app_platform_policy() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_platform_policy() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_platform_policy() TO rdl_app, rdl_worker;

-- Owners and operators set or clear a rule (both values null clears it).
CREATE FUNCTION platform_policy_set(p_key text, p_bool boolean, p_int integer) RETURNS void
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator']);
    IF p_key NOT IN ('export', 'ai', 'mfa', 'retention') THEN
        RAISE EXCEPTION 'unknown policy' USING ERRCODE = '22023';
    END IF;
    IF p_bool IS NULL AND p_int IS NULL THEN
        DELETE FROM platform_policy WHERE key = p_key;
    ELSE
        INSERT INTO platform_policy (key, bool_value, int_value, updated_by) VALUES (p_key, p_bool, p_int, app_user_id())
            ON CONFLICT (key) DO UPDATE SET bool_value = EXCLUDED.bool_value, int_value = EXCLUDED.int_value,
                updated_by = EXCLUDED.updated_by, updated_at = now();
    END IF;
    PERFORM platform_log('policy.set', NULL, jsonb_build_object('key', p_key, 'bool', p_bool, 'int', p_int));
END $$;
ALTER FUNCTION platform_policy_set(text, boolean, integer) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_policy_set(text, boolean, integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION platform_policy_set(text, boolean, integer) TO rdl_app;
