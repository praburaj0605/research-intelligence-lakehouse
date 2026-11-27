//! US-2.3 / US-2.5: tenant isolation at the metadata layer.
//! Acceptance (doc 05): a user in tenant A cannot resolve, list or read tenant B.

#![allow(clippy::unwrap_used)]

use rdl_core::{ProjectId, Role, TenantId, UserId, WorkspaceId};
use rdl_db::testing::test_db;
use rdl_db::{Db, DbError, NewProject};

struct Fixture {
    user: UserId,
    tenant: TenantId,
    workspace: WorkspaceId,
    project: ProjectId,
}

async fn fixture(db: &Db, subject: &str) -> Fixture {
    let u = db
        .upsert_user(subject, Some(&format!("{subject}@example.org")), None)
        .await
        .expect("user");
    let user = UserId(u.id);
    let t = db
        .create_org_tenant(user, &format!("{subject} lab"))
        .await
        .expect("tenant");
    let tenant = TenantId(t.id);
    let scope = db
        .resolve_scope(user, tenant)
        .await
        .expect("resolve")
        .expect("member");
    let ws = db.create_workspace(&scope, "Main").await.expect("ws");
    let p = db
        .create_project(
            &scope,
            WorkspaceId(ws.id),
            NewProject {
                title: format!("{subject} study"),
                ..Default::default()
            },
        )
        .await
        .expect("project");
    Fixture {
        user,
        tenant,
        workspace: WorkspaceId(ws.id),
        project: ProjectId(p.id),
    }
}

#[tokio::test]
async fn non_member_cannot_resolve_foreign_tenant() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let b = fixture(&t.db, "bob").await;
    assert!(
        t.db.resolve_scope(a.user, b.tenant)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        t.db.resolve_scope(b.user, a.tenant)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        t.db.resolve_scope(a.user, a.tenant)
            .await
            .unwrap()
            .unwrap()
            .role,
        Role::TenantAdmin
    );
}

#[tokio::test]
async fn list_my_tenants_only_returns_memberships() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let _b = fixture(&t.db, "bob").await;
    let mine = t.db.list_my_tenants(a.user).await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].tenant.id, a.tenant.as_uuid());
}

#[tokio::test]
async fn scoped_reads_never_return_foreign_rows() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let b = fixture(&t.db, "bob").await;
    let sa = t.db.resolve_scope(a.user, a.tenant).await.unwrap().unwrap();

    // Guessing another tenant's ids from inside your own scope yields NotFound.
    assert!(matches!(
        t.db.get_workspace(&sa, b.workspace).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        t.db.get_project(&sa, b.project).await,
        Err(DbError::NotFound)
    ));
    assert!(
        t.db.list_projects(&sa, b.workspace)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(t.db.list_workspaces(&sa).await.unwrap().len(), 1);
    assert_eq!(
        t.db.get_project(&sa, a.project).await.unwrap().id,
        a.project.as_uuid()
    );
}

#[tokio::test]
async fn project_cannot_attach_to_foreign_tenant_workspace() {
    // The composite (tenant_id, workspace_id) foreign key means a project
    // created in tenant A can never reference tenant B's workspace.
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let b = fixture(&t.db, "bob").await;
    let sa = t.db.resolve_scope(a.user, a.tenant).await.unwrap().unwrap();

    // Project in A's tenant pointing at B's workspace → rejected by composite FK.
    let r =
        t.db.create_project(
            &sa,
            b.workspace,
            NewProject {
                title: "x".into(),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(r, Err(DbError::NotFound)), "{r:?}");
}

#[tokio::test]
async fn raw_queries_without_context_see_nothing() {
    let t = test_db().await;
    let _a = fixture(&t.db, "alice").await;
    let _b = fixture(&t.db, "bob").await;
    // App role, no app.tenant_id set: default deny.
    for table in ["tenants", "memberships", "workspaces", "projects"] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(t.db.pool())
                .await
                .unwrap();
        assert_eq!(n, 0, "{table} leaked rows without tenant context");
    }
    // Sanity: rows do exist (owner connection; superuser bypasses RLS).
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
        .fetch_one(t.admin.pool())
        .await
        .unwrap();
    assert_eq!(n, 2);
}

#[tokio::test]
async fn raw_query_in_tenant_a_context_cannot_see_or_write_tenant_b() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let b = fixture(&t.db, "bob").await;
    let sa = t.db.resolve_scope(a.user, a.tenant).await.unwrap().unwrap();

    let mut tx = t.db.tenant_tx(&sa).await.unwrap();
    // No WHERE clause at all — RLS alone must filter.
    let ids: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM projects")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(ids, vec![a.project.as_uuid()]);
    // Attempt to update B's project from A's context: zero rows affected.
    let res = sqlx::query("UPDATE projects SET title = 'pwned' WHERE id = $1")
        .bind(b.project.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(res.rows_affected(), 0);
    // Attempt to insert a workspace into B's tenant: WITH CHECK rejects it.
    let ins = sqlx::query(
        "INSERT INTO workspaces (id, tenant_id, name, created_by) VALUES ($1, $2, 'evil', $3)",
    )
    .bind(uuid::Uuid::now_v7())
    .bind(b.tenant.as_uuid())
    .bind(a.user.as_uuid())
    .execute(&mut *tx)
    .await;
    assert!(
        ins.is_err(),
        "RLS WITH CHECK must reject cross-tenant insert"
    );
    drop(tx);

    let sb = t.db.resolve_scope(b.user, b.tenant).await.unwrap().unwrap();
    assert_eq!(
        t.db.get_project(&sb, b.project).await.unwrap().title,
        "bob study"
    );
}

#[tokio::test]
async fn context_does_not_leak_across_pooled_connections() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let sa = t.db.resolve_scope(a.user, a.tenant).await.unwrap().unwrap();
    for _ in 0..20 {
        let mut tx = t.db.tenant_tx(&sa).await.unwrap();
        let _: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
            .fetch_one(t.db.pool())
            .await
            .unwrap();
        assert_eq!(n, 0, "tenant context survived the transaction");
    }
}

#[tokio::test]
async fn personal_tenant_provisioning_is_idempotent_and_concurrent_safe() {
    let t = test_db().await;
    let u =
        t.db.upsert_user("carol", None, Some("Carol"))
            .await
            .unwrap();
    let user = UserId(u.id);
    let (r1, r2, r3) = tokio::join!(
        t.db.ensure_personal_tenant(user),
        t.db.ensure_personal_tenant(user),
        t.db.ensure_personal_tenant(user)
    );
    let (r1, r2, r3) = (r1.unwrap(), r2.unwrap(), r3.unwrap());
    assert_eq!(r1.id, r2.id);
    assert_eq!(r2.id, r3.id);
    let mine = t.db.list_my_tenants(user).await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].role, "tenant_admin");
    let s =
        t.db.resolve_scope(user, TenantId(r1.id))
            .await
            .unwrap()
            .unwrap();
    let ws = t.db.list_workspaces(&s).await.unwrap();
    assert_eq!(ws.len(), 1);
    assert_eq!(ws[0].name, "Personal");
}

#[tokio::test]
async fn invitations_are_accepted_only_by_the_verified_invitee() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let dave =
        t.db.upsert_user("dave", Some("Dave@Example.org"), None)
            .await
            .unwrap();
    let eve =
        t.db.upsert_user("eve", Some("eve@example.org"), None)
            .await
            .unwrap();
    let sa = t.db.resolve_scope(a.user, a.tenant).await.unwrap().unwrap();
    // Existing and unknown emails behave identically.
    t.db.invite_member(&sa, " Dave@Example.org ", Role::ReadOnly)
        .await
        .unwrap();
    t.db.invite_member(&sa, "nobody@example.org", Role::Researcher)
        .await
        .unwrap();
    // Re-inviting replaces the pending role instead of failing.
    t.db.invite_member(&sa, "dave@example.org", Role::Researcher)
        .await
        .unwrap();
    assert!(
        t.db.resolve_scope(UserId(dave.id), a.tenant)
            .await
            .unwrap()
            .is_none(),
        "not a member until accepted"
    );
    // Someone else cannot claim Dave's invitation.
    assert_eq!(
        t.db.accept_invitations(UserId(eve.id), "eve@example.org", None)
            .await
            .unwrap(),
        0
    );
    assert!(
        t.db.resolve_scope(UserId(eve.id), a.tenant)
            .await
            .unwrap()
            .is_none()
    );
    // Dave accepts with his verified email; once only.
    assert_eq!(
        t.db.accept_invitations(UserId(dave.id), "dave@example.org", None)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        t.db.accept_invitations(UserId(dave.id), "dave@example.org", None)
            .await
            .unwrap(),
        0
    );
    let sd =
        t.db.resolve_scope(UserId(dave.id), a.tenant)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(sd.role, Role::Researcher);
    assert_eq!(
        t.db.get_project(&sd, a.project).await.unwrap().id,
        a.project.as_uuid()
    );
    // An invitee only ever sees invitations addressed to them.
    let mut tx = t.db.user_tx(UserId(eve.id)).await.unwrap();
    sqlx::query("SELECT set_config('app.user_email', 'eve@example.org', true)")
        .execute(&mut *tx)
        .await
        .unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM invitations")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(n, 0);
    drop(tx);
    // Validation.
    assert!(matches!(
        t.db.invite_member(&sa, "dave@example.org", Role::PlatformAdmin)
            .await,
        Err(DbError::Invalid(_))
    ));
    for bad in ["", "no-at-sign", "@example.org", "a@b", "a b@example.org"] {
        assert!(
            matches!(
                t.db.invite_member(&sa, bad, Role::Researcher).await,
                Err(DbError::Invalid(_))
            ),
            "{bad:?}"
        );
    }
    // Audit: invitation ids and roles, never the email address.
    let log = serde_json::to_string(&t.db.list_audit(&sa, 50, None).await.unwrap()).unwrap();
    assert!(!log.to_lowercase().contains("@example.org"));
}

#[tokio::test]
async fn input_validation_rejects_bad_names() {
    let t = test_db().await;
    let a = fixture(&t.db, "alice").await;
    let sa = t.db.resolve_scope(a.user, a.tenant).await.unwrap().unwrap();
    assert!(matches!(
        t.db.create_workspace(&sa, "   ").await,
        Err(DbError::Invalid(_))
    ));
    assert!(matches!(
        t.db.create_workspace(&sa, "Main").await,
        Err(DbError::Conflict(_))
    ));
    let long = "x".repeat(301);
    let r =
        t.db.create_project(
            &sa,
            a.workspace,
            NewProject {
                title: long,
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(r, Err(DbError::Invalid(_))));
}

#[tokio::test]
async fn app_role_cannot_bypass_rls_but_superuser_is_detected() {
    let t = test_db().await;
    t.db.assert_rls_enforced().await.unwrap();
    assert!(matches!(
        t.admin.assert_rls_enforced().await,
        Err(DbError::Invalid(_))
    ));
}

/// DG-7 / T1: every table that holds tenant data has row-level security
/// enabled and forced, so a table added later without policies fails here.
/// Tables with a `tenant_id` column are tenant data by construction.
#[tokio::test]
async fn every_tenant_table_has_forced_row_level_security() {
    let t = test_db().await;
    let rows: Vec<(String, bool, bool)> = sqlx::query_as(
        "SELECT c.relname::text, c.relrowsecurity, c.relforcerowsecurity
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
           AND EXISTS (SELECT 1 FROM pg_attribute a
                       WHERE a.attrelid = c.oid AND a.attname = 'tenant_id' AND NOT a.attisdropped)
         ORDER BY 1",
    )
    .fetch_all(t.admin.pool())
    .await
    .unwrap();
    assert!(rows.len() >= 20, "found only {} tenant tables", rows.len());
    let unprotected: Vec<&str> = rows
        .iter()
        .filter(|(_, enabled, forced)| !(*enabled && *forced))
        .map(|(n, ..)| n.as_str())
        .collect();
    assert!(
        unprotected.is_empty(),
        "tables without forced RLS: {unprotected:?}"
    );
}
