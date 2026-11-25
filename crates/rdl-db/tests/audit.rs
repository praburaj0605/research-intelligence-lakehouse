//! US-10.2a: audit trail is atomic, tenant-isolated, append-only and minimal.

#![allow(clippy::unwrap_used)]

use rdl_core::{Role, TenantId, UserId, WorkspaceId};
use rdl_db::testing::test_db;
use rdl_db::{AuditEvent, DbError, NewProject, Outcome, with_request_id};

async fn org(db: &rdl_db::Db, sub: &str) -> (UserId, TenantId, rdl_core::TenantScope) {
    let u = db
        .upsert_user(sub, Some(&format!("{sub}@example.org")), None)
        .await
        .unwrap();
    let t = db
        .create_org_tenant(UserId(u.id), &format!("{sub} lab"))
        .await
        .unwrap();
    let s = db
        .resolve_scope(UserId(u.id), TenantId(t.id))
        .await
        .unwrap()
        .unwrap();
    (UserId(u.id), TenantId(t.id), s)
}

#[tokio::test]
async fn mutations_write_audit_events_with_request_id() {
    let t = test_db().await;
    let (user, tenant, s) = org(&t.db, "alice").await;
    let p = with_request_id("req-123".into(), async {
        let ws = t.db.create_workspace(&s, "Main").await.unwrap();
        t.db.create_project(
            &s,
            WorkspaceId(ws.id),
            NewProject {
                title: "Secret cohort study".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
    })
    .await;

    let log = t.db.list_audit(&s, 100, None).await.unwrap();
    let actions: Vec<&str> = log.iter().map(|e| e.action.as_str()).collect();
    assert_eq!(
        actions,
        vec!["project.create", "workspace.create", "tenant.create"],
        "newest first"
    );
    let pe = &log[0];
    assert_eq!(pe.resource_id, Some(p.id));
    assert_eq!(pe.tenant_id, tenant.as_uuid());
    assert_eq!(pe.actor_id, Some(user.as_uuid()));
    assert_eq!(pe.outcome, "success");
    assert_eq!(pe.request_id.as_deref(), Some("req-123"));
    assert_eq!(
        log[2].request_id, None,
        "outside a request scope there is no id"
    );
    // Minimal metadata: the project title never reaches the audit log.
    let all = serde_json::to_string(&log).unwrap();
    assert!(!all.contains("Secret cohort"), "{all}");
}

#[tokio::test]
async fn failed_mutation_leaves_no_audit_event() {
    let t = test_db().await;
    let (_, _, s) = org(&t.db, "alice").await;
    t.db.create_workspace(&s, "Main").await.unwrap();
    assert!(matches!(
        t.db.create_workspace(&s, "Main").await,
        Err(DbError::Conflict(_))
    ));
    let n =
        t.db.list_audit(&s, 100, None)
            .await
            .unwrap()
            .iter()
            .filter(|e| e.action == "workspace.create")
            .count();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn audit_is_tenant_isolated() {
    let t = test_db().await;
    let (_, ta, sa) = org(&t.db, "alice").await;
    let (_, _tb, sb) = org(&t.db, "bob").await;
    t.db.create_workspace(&sb, "B only").await.unwrap();
    let a = t.db.list_audit(&sa, 100, None).await.unwrap();
    assert!(a.iter().all(|e| e.tenant_id == ta.as_uuid()));
    assert_eq!(a.len(), 1);
    // Raw read without context: nothing.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events")
        .fetch_one(t.db.pool())
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn audit_is_append_only_even_for_the_owner() {
    let t = test_db().await;
    let (_, _, s) = org(&t.db, "alice").await;
    let id = t.db.list_audit(&s, 1, None).await.unwrap()[0].id;

    // App role: no UPDATE/DELETE privilege at all.
    let mut tx = t.db.tenant_tx(&s).await.unwrap();
    assert!(
        sqlx::query("UPDATE audit_events SET outcome = 'failure' WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .is_err()
    );
    drop(tx);
    let mut tx = t.db.tenant_tx(&s).await.unwrap();
    assert!(
        sqlx::query("DELETE FROM audit_events WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .is_err()
    );
    drop(tx);
    // Owner/superuser: blocked by trigger.
    for sql in [
        "UPDATE audit_events SET outcome = 'failure'",
        "DELETE FROM audit_events",
        "TRUNCATE audit_events",
    ] {
        let r = sqlx::query(sql).execute(t.admin.pool()).await;
        assert!(r.is_err(), "{sql} must be rejected");
    }
    assert_eq!(
        t.db.list_audit(&s, 10, None).await.unwrap()[0].outcome,
        "success"
    );
}

#[tokio::test]
async fn denied_events_and_member_changes_are_recorded() {
    let t = test_db().await;
    let (_, tenant, s) = org(&t.db, "alice").await;
    let bob =
        t.db.upsert_user("bob", Some("bob@example.org"), None)
            .await
            .unwrap();
    t.db.invite_member(&s, "bob@example.org", Role::ReadOnly)
        .await
        .unwrap();
    t.db.accept_invitations(UserId(bob.id), "bob@example.org", None)
        .await
        .unwrap();
    let sb =
        t.db.resolve_scope(UserId(bob.id), tenant)
            .await
            .unwrap()
            .unwrap();
    t.db.record_audit(
        &sb,
        AuditEvent {
            action: "project.create",
            resource_type: "tenant",
            resource_id: Some(tenant.as_uuid()),
            outcome: Outcome::Denied,
            metadata: serde_json::json!({"role": "read_only"}),
        },
    )
    .await
    .unwrap();
    let log = t.db.list_audit(&s, 10, None).await.unwrap();
    assert_eq!(log[0].outcome, "denied");
    assert_eq!(log[0].actor_id, Some(bob.id));
    assert_eq!(log[1].action, "membership.accept");
    assert_eq!(log[1].metadata["role"], "read_only");
    assert_eq!(log[2].action, "invitation.create");
}

#[tokio::test]
async fn pagination_with_cursor_is_complete_and_disjoint() {
    let t = test_db().await;
    let (_, _, s) = org(&t.db, "alice").await;
    for i in 0..7 {
        t.db.create_workspace(&s, &format!("ws{i}")).await.unwrap();
    }
    let mut seen = vec![];
    let mut cursor = None;
    loop {
        let page = t.db.list_audit(&s, 3, cursor).await.unwrap();
        if page.is_empty() {
            break;
        }
        let last = page.last().unwrap();
        cursor = Some((last.occurred_at, last.id));
        seen.extend(page.into_iter().map(|e| e.id));
    }
    assert_eq!(seen.len(), 8); // tenant.create + 7 workspaces
    let mut dedup = seen.clone();
    dedup.sort();
    dedup.dedup();
    assert_eq!(dedup.len(), 8);
}

#[tokio::test]
async fn personal_tenant_provisioning_is_audited_exactly_once() {
    let t = test_db().await;
    let u = t.db.upsert_user("carol", None, None).await.unwrap();
    let user = UserId(u.id);
    let (a, b) = tokio::join!(
        t.db.ensure_personal_tenant(user),
        t.db.ensure_personal_tenant(user)
    );
    let tenant = TenantId(a.unwrap().id);
    assert_eq!(b.unwrap().id, tenant.as_uuid());
    let s = t.db.resolve_scope(user, tenant).await.unwrap().unwrap();
    let log = t.db.list_audit(&s, 10, None).await.unwrap();
    let provisions: Vec<_> = log
        .iter()
        .filter(|e| e.action == "tenant.provision")
        .collect();
    assert_eq!(provisions.len(), 1, "{log:?}");
    assert_eq!(provisions[0].actor_id, Some(user.as_uuid()));
}

#[tokio::test]
async fn security_log_is_write_only_for_the_app_and_append_only() {
    let t = test_db().await;
    let (user, tenant, _) = org(&t.db, "alice").await;
    with_request_id(
        "req-sec".into(),
        t.db.record_security_event(
            "tenant.probe",
            Some(user),
            Some(tenant),
            "project.read",
            serde_json::json!({}),
        ),
    )
    .await
    .unwrap();
    // The app role cannot read it back.
    assert!(
        sqlx::query("SELECT count(*) FROM security_events")
            .fetch_one(t.db.pool())
            .await
            .is_err()
    );
    // The security reader can.
    let rows: Vec<(String, Option<uuid::Uuid>, Option<String>)> =
        sqlx::query_as("SELECT kind, actor_id, request_id FROM security_events")
            .fetch_all(t.security.pool())
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![(
            "tenant.probe".to_string(),
            Some(user.as_uuid()),
            Some("req-sec".to_string())
        )]
    );
    // The reader cannot write, and nobody can change history.
    assert!(
        sqlx::query(
            "INSERT INTO security_events (id, kind, action) VALUES (gen_random_uuid(), 'x.y', 'z')"
        )
        .execute(t.security.pool())
        .await
        .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM security_events")
            .execute(t.admin.pool())
            .await
            .is_err()
    );
    // Tenant audit logs are unaffected.
    let s = t.db.resolve_scope(user, tenant).await.unwrap().unwrap();
    assert!(
        t.db.list_audit(&s, 50, None)
            .await
            .unwrap()
            .iter()
            .all(|e| e.action != "project.read")
    );
}
