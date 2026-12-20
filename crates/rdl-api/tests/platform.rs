//! AM-1 (TD-072): platform roles, organisation provisioning and lifecycle, the
//! platform audit log, closed creation and the read-only suspended state.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": format!("{sub}@example.org"), "email_verified": true });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

async fn state(open: bool) -> (rdl_api::AppState, rdl_db::Db) {
    let t = rdl_db::testing::test_db().await;
    let mut s = common::settings(dev_auth());
    s.platform.org_creation = Some(if open {
        rdl_api::config::OrgCreation::Open
    } else {
        rdl_api::config::OrgCreation::Closed
    });
    // Keep the test database alive for the state's lifetime.
    let admin = t.admin.clone();
    Box::leak(Box::new(t.admin.clone()));
    (rdl_api::AppState::new(t.db.clone(), s).unwrap(), admin)
}

async fn sign_in(s: &rdl_api::AppState, t: &str) -> Value {
    let (st, me) = call(s, "GET", "/v1/me", Some(t), None).await;
    assert_eq!(st, StatusCode::OK);
    me
}

#[tokio::test]
async fn bootstrap_roles_and_provisioning() {
    let (s, admin) = state(false).await;
    let (root, ops, aud, eve) = (token("root"), token("ops"), token("aud"), token("eve"));
    for t in [&root, &ops, &aud, &eve] {
        sign_in(&s, t).await;
    }
    // Nobody has a platform role yet, and there is no way to claim one through the API.
    let (_, me) = call(&s, "GET", "/v1/platform/me", Some(&eve), None).await;
    assert_eq!(me["role"], Value::Null);
    let (st, _) = call(&s, "POST", "/v1/platform/bootstrap", Some(&eve), None).await;
    assert!(
        st == StatusCode::NOT_FOUND || st == StatusCode::METHOD_NOT_ALLOWED,
        "{st}"
    );
    let (st, _) = call(&s, "GET", "/v1/platform/tenants", Some(&eve), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // The application role cannot grant it either, even with SQL of its own.
    let app_role_grant = sqlx::query("SELECT platform_bootstrap_owner()")
        .execute(s.db.pool())
        .await;
    assert!(app_role_grant.is_err());
    // Nobody who has not signed in can be made an owner by the operator command.
    assert!(
        !admin
            .grant_platform_owner_by_email("ghost@example.org")
            .await
            .unwrap()
    );

    // The operator command makes the first owner. It can be run again (idempotent).
    common::grant_platform_owner(&admin, "root@example.org").await;
    common::grant_platform_owner(&admin, "ROOT@example.org").await;
    let (_, me) = call(&s, "GET", "/v1/platform/me", Some(&root), None).await;
    assert_eq!(me["role"], "platform_owner");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM platform_audit_events WHERE action = 'platform_member.set' AND metadata->>'source' = 'operator_command'")
        .fetch_one(admin.pool()).await.unwrap();
    assert_eq!(n, 2);

    // Owners assign roles; operators and auditors cannot.
    for (who, role) in [
        ("ops@example.org", "platform_operator"),
        ("aud@example.org", "platform_auditor"),
    ] {
        let (st, _) = call(
            &s,
            "PUT",
            "/v1/platform/members",
            Some(&root),
            Some(json!({"email": who, "role": role})),
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT);
    }
    let (st, _) = call(
        &s,
        "PUT",
        "/v1/platform/members",
        Some(&ops),
        Some(json!({"email": "eve@example.org", "role": "platform_owner"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "PUT",
        "/v1/platform/members",
        Some(&root),
        Some(json!({"email": "eve@example.org", "role": "root"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    // The last owner can be neither demoted nor removed.
    for role in [Value::Null, json!("support")] {
        let (st, _) = call(
            &s,
            "PUT",
            "/v1/platform/members",
            Some(&root),
            Some(json!({"email": "root@example.org", "role": role})),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
    }

    // Provisioning: operators only; the auditor reads but cannot create.
    let body =
        json!({"name": "Demo University", "plan": "research", "owner_email": "dean@example.org"});
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&aud),
        Some(body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&eve),
        Some(body.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, bad) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&ops),
        Some(json!({"name": "X", "plan": "gold", "owner_email": "d@example.org"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (st, created) = call(&s, "POST", "/v1/platform/tenants", Some(&ops), Some(body)).await;
    assert_eq!(st, StatusCode::CREATED);
    let tid = created["id"].as_str().unwrap().to_string();

    let (_, list) = call(&s, "GET", "/v1/platform/tenants", Some(&aud), None).await;
    let row = &list.as_array().unwrap()[0];
    assert_eq!(
        (
            row["name"].as_str(),
            row["plan"].as_str(),
            row["status"].as_str(),
            row["members"].as_i64()
        ),
        (
            Some("Demo University"),
            Some("research"),
            Some("active"),
            Some(0)
        )
    );

    // The invited owner joins on sign-in and is the organisation's admin.
    let dean = token("dean");
    let me = sign_in(&s, &dean).await;
    let tenants = me["tenants"].as_array().unwrap();
    let org = tenants.iter().find(|t| t["id"] == tid.as_str()).unwrap();
    assert_eq!(org["role"], "tenant_admin");

    // The platform log holds the lifecycle events, with no email anywhere.
    let (st, log) = call(&s, "GET", "/v1/platform/audit", Some(&aud), None).await;
    assert_eq!(st, StatusCode::OK);
    let text = log.to_string();
    for a in ["platform_member.set", "tenant.provision"] {
        assert!(text.contains(a), "{a} missing: {text}");
    }
    assert!(
        !text.contains("dean@example.org") && !text.contains("example.org"),
        "email leaked: {text}"
    );
    let (st, _) = call(&s, "GET", "/v1/platform/audit", Some(&ops), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // …and the organisation sees the provisioning in its own log.
    let (_, own) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&dean),
        None,
    )
    .await;
    assert!(own.to_string().contains("tenant.provision"));
}

#[tokio::test]
async fn suspension_is_read_only_and_lifecycle_rules_hold() {
    let (s, admin) = state(false).await;
    let (root, dean) = (token("root"), token("dean"));
    sign_in(&s, &root).await;
    common::grant_platform_owner(&admin, "root@example.org").await;
    let (_, c) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&root),
        Some(json!({"name": "Lab", "owner_email": "dean@example.org"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap().to_string();
    sign_in(&s, &dean).await;
    let ws = format!("/v1/tenants/{tid}/workspaces");
    let (st, _) = call(
        &s,
        "POST",
        &ws,
        Some(&dean),
        Some(json!({"name": "Genomics"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let status = format!("/v1/platform/tenants/{tid}/status");
    // A reason is required; an unknown status is refused.
    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&root),
        Some(json!({"status": "suspended"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&root),
        Some(json!({"status": "erased", "reason": "x"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    // A person without a platform role cannot suspend.
    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&dean),
        Some(json!({"status": "suspended", "reason": "x"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&root),
        Some(json!({"status": "suspended", "reason": "payment overdue"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    // Reads still work; writes and member changes are refused with a clear code.
    let (st, _) = call(&s, "GET", &ws, Some(&dean), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, e) = call(&s, "POST", &ws, Some(&dean), Some(json!({"name": "More"}))).await;
    assert_eq!(
        (st, e["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("tenant_suspended"))
    );
    let (st, e) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&dean),
        Some(json!({"email": "x@example.org", "role": "read_only"})),
    )
    .await;
    assert_eq!(
        (st, e["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("tenant_suspended"))
    );
    // The organisation's own log records the platform action.
    let (_, own) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&dean),
        None,
    )
    .await;
    assert!(own.to_string().contains("tenant.status"));

    // Reinstating restores writes; deletion is scheduled with a grace period and can be cancelled.
    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&root),
        Some(json!({"status": "active"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(&s, "POST", &ws, Some(&dean), Some(json!({"name": "More"}))).await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&root),
        Some(json!({"status": "pending_deletion", "reason": "closing"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, list) = call(&s, "GET", "/v1/platform/tenants", Some(&root), None).await;
    assert!(list[0]["deletion_scheduled_at"].is_string());
    let (st, _) = call(&s, "POST", &ws, Some(&dean), Some(json!({"name": "Late"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "POST",
        &status,
        Some(&root),
        Some(json!({"status": "active"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (_, list) = call(&s, "GET", "/v1/platform/tenants", Some(&root), None).await;
    assert!(list[0]["deletion_scheduled_at"].is_null());
}

#[tokio::test]
async fn closed_creation_blocks_self_service_but_not_personal_tenants() {
    let (closed, _) = state(false).await;
    let bea = token("bea");
    let me = sign_in(&closed, &bea).await;
    assert!(me["personal_tenant_id"].is_string());
    let (st, e) = call(
        &closed,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Mine"})),
    )
    .await;
    assert_eq!(
        (st, e["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("org_creation_closed"))
    );
    let (open, _) = state(true).await;
    let (st, _) = call(
        &open,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Mine"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
}

#[tokio::test]
async fn platform_roles_cannot_read_tenant_data() {
    let (s, admin) = state(true).await;
    let (root, bea) = (token("root"), token("bea"));
    sign_in(&s, &root).await;
    common::grant_platform_owner(&admin, "root@example.org").await;
    let (_, t) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Private"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap();
    // A platform owner is not a member: the tenant reads as nonexistent.
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&root),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&root),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn platform_rules_are_set_by_owners_and_operators_only() {
    let (s, admin) = state(false).await;
    let (root, ops, sup) = (token("root"), token("pol-ops"), token("pol-sup"));
    for t in [&root, &ops, &sup] {
        sign_in(&s, t).await;
    }
    common::grant_platform_owner(&admin, "root@example.org").await;
    for (who, role) in [
        ("pol-ops@example.org", "platform_operator"),
        ("pol-sup@example.org", "support"),
    ] {
        call(
            &s,
            "PUT",
            "/v1/platform/members",
            Some(&root),
            Some(json!({"email": who, "role": role})),
        )
        .await;
    }
    let put = |k: &str| format!("/v1/platform/policy/{k}");
    let (st, _) = call(
        &s,
        "PUT",
        &put("export"),
        Some(&sup),
        Some(json!({"value": false})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "PUT",
        &put("export"),
        Some(&ops),
        Some(json!({"value": false})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = call(
        &s,
        "PUT",
        &put("retention"),
        Some(&ops),
        Some(json!({"days": 90})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    for (k, body) in [
        ("nonsense", json!({"value": true})),
        ("retention", json!({"days": 0})),
        ("mfa", json!({"days": 5})),
    ] {
        let (st, _) = call(&s, "PUT", &put(k), Some(&ops), Some(body)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{k}");
    }
    let (st, p) = call(&s, "GET", "/v1/platform/policy", Some(&sup), None).await;
    assert_eq!(
        (st, p["export"].clone(), p["retention_max_days"].clone()),
        (StatusCode::OK, json!(false), json!(90))
    );
    let eve = token("pol-eve");
    sign_in(&s, &eve).await;
    let (st, _) = call(&s, "GET", "/v1/platform/policy", Some(&eve), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // Clearing a rule.
    let (st, _) = call(
        &s,
        "PUT",
        &put("export"),
        Some(&ops),
        Some(json!({"value": null})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, p) = call(&s, "GET", "/v1/platform/policy", Some(&ops), None).await;
    assert_eq!(p["export"], json!(null));
    let (_, a) = call(&s, "GET", "/v1/platform/audit", Some(&root), None).await;
    assert!(a.to_string().contains("policy.set"));
}
