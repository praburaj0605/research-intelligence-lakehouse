//! S7: the isolation rules are checked against the live catalogue, not a list of
//! tables someone remembered to update. Every table that points at `tenants` or
//! carries a `tenant_id` must force row-level security and have a policy. A table
//! with a direct foreign key to `tenants` must also be reachable by the erasure role
//! (`grant_eraser_on_tenant_tables()`). Tables reached only through a parent are
//! removed by `ON DELETE CASCADE`, which needs no grant of its own. A new table that
//! forgets any of this fails here.

#![allow(clippy::unwrap_used)]

mod common;

use sqlx::Row;

/// Tables that hold tenant ids on purpose without being tenant data. Adding one needs a reason.
const EXEMPT: &[(&str, &str)] = &[(
    "platform_audit_events",
    "platform-level log: no policy on purpose, written and read only through SECURITY DEFINER functions, append-only by trigger",
)];

#[tokio::test]
async fn every_tenant_table_forces_rls_has_a_policy_and_an_eraser_grant() {
    let (_state, t) = common::state_and_db(common::dev_auth()).await;
    let rows = sqlx::query(
        "SELECT c.relname AS name, c.relrowsecurity AS rls, c.relforcerowsecurity AS forced,
                (SELECT count(*) FROM pg_policy p WHERE p.polrelid = c.oid) AS policies,
                has_table_privilege('rdl_eraser', c.oid, 'SELECT') AS can_select,
                has_table_privilege('rdl_eraser', c.oid, 'DELETE') AS can_delete,
                EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = c.oid AND k.contype = 'f' AND k.confrelid = 'tenants'::regclass) AS direct
           FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r'
            AND (EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'tenant_id' AND NOT a.attisdropped)
              OR EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = c.oid AND k.contype = 'f' AND k.confrelid = 'tenants'::regclass))
          ORDER BY c.relname",
    )
    .fetch_all(t.admin.pool())
    .await
    .unwrap();
    assert!(
        rows.len() > 20,
        "catalogue query found only {} tables",
        rows.len()
    );
    let mut bad = Vec::new();
    for r in &rows {
        let name: String = r.get("name");
        if EXEMPT.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let rls: bool = r.get("rls");
        let forced: bool = r.get("forced");
        let policies: i64 = r.get("policies");
        let sel: bool = r.get("can_select");
        let del: bool = r.get("can_delete");
        let direct: bool = r.get("direct");
        if !rls || !forced || policies == 0 || (direct && !(sel && del)) {
            bad.push(format!("{name}: rls={rls} forced={forced} policies={policies} eraser_select={sel} eraser_delete={del}"));
        }
    }
    assert!(
        bad.is_empty(),
        "tables breaking the isolation rules:\n{}",
        bad.join("\n")
    );
}
