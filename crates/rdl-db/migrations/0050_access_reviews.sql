-- AM-5.2 / TD-082: periodic access review. An owner starts a review; it
-- snapshots everyone with elevated access (owners, admins, workspace owners,
-- data stewards) and every guest. Each person is kept or removed, by someone
-- other than themselves. The review closes when every item is decided.
CREATE TABLE access_reviews (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    created_by uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    closed_at  timestamptz
);
CREATE UNIQUE INDEX access_reviews_one_open ON access_reviews (tenant_id) WHERE closed_at IS NULL;
CREATE TABLE access_review_items (
    review_id  uuid NOT NULL REFERENCES access_reviews (id) ON DELETE CASCADE,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users (id),
    role       text NOT NULL,
    is_owner   boolean NOT NULL,
    is_guest   boolean NOT NULL,
    decision   text CHECK (decision IN ('keep', 'remove')),
    decided_by uuid REFERENCES users (id),
    decided_at timestamptz,
    PRIMARY KEY (review_id, user_id),
    CHECK ((decision IS NULL) = (decided_by IS NULL)),
    CHECK (decided_by IS NULL OR decided_by <> user_id)
);
DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['access_reviews', 'access_review_items'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY %I ON %I USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id())', t || '_tenant', t);
    EXECUTE format('GRANT SELECT, INSERT, UPDATE ON %I TO rdl_app', t);
  END LOOP;
END $$;
-- tenant erasure (0045) must reach the new tables, and 0049's support_access_requests.
SELECT grant_eraser_on_tenant_tables();
