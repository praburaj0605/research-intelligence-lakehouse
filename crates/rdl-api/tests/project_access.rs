//! ID-005 / US-3.5: restricted projects, project roles and sharing.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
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

async fn ok(s: &AppState, method: &str, path: &str, tok: &str, body: Option<Value>) -> Value {
    let (st, v) = call(s, method, path, Some(tok), body).await;
    assert!(st.is_success(), "{method} {path}: {st} {v}");
    v
}

#[tokio::test]
async fn restricted_projects_are_invisible_and_roles_limit_writes() {
    let s = common::state_with(dev_auth()).await;
    let (alice, bob, carol) = (token("pa-alice"), token("pa-bob"), token("pa-carol"));
    let t = ok(
        &s,
        "POST",
        "/v1/tenants",
        &alice,
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap().to_string();
    for (who, role) in [("pa-bob", "researcher"), ("pa-carol", "researcher")] {
        let (st, _) = call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&alice),
            Some(json!({"email": format!("{who}@example.org"), "role": role})),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    // Invitations are accepted on first sign-in.
    ok(&s, "GET", "/v1/me", &bob, None).await;
    ok(&s, "GET", "/v1/me", &carol, None).await;
    let w = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        &alice,
        Some(json!({"name": "Main"})),
    )
    .await;
    let wid = w["id"].as_str().unwrap();
    let projects = format!("/v1/tenants/{tid}/workspaces/{wid}/projects");
    let secret = ok(
        &s,
        "POST",
        &projects,
        &alice,
        Some(json!({"title": "Sensitive cohort"})),
    )
    .await;
    let open = ok(
        &s,
        "POST",
        &projects,
        &alice,
        Some(json!({"title": "Open study"})),
    )
    .await;
    let (pid, oid) = (
        secret["id"].as_str().unwrap().to_string(),
        open["id"].as_str().unwrap().to_string(),
    );
    assert_eq!(
        secret["visibility"], "tenant",
        "projects start visible to the workspace"
    );
    let p = format!("/v1/tenants/{tid}/projects/{pid}");
    let report = |tok: String, project: String| {
        let s = s.clone();
        let tid = tid.clone();
        async move {
            call(
                &s,
                "POST",
                &format!("/v1/tenants/{tid}/projects/{project}/reports"),
                Some(&tok),
                Some(json!({"title": "R"})),
            )
            .await
            .0
        }
    };
    assert_eq!(
        call(&s, "GET", &p, Some(&bob), None).await.0,
        StatusCode::OK
    );

    // Only owners and admins manage access.
    let (st, _) = call(
        &s,
        "PUT",
        &format!("{p}/visibility"),
        Some(&bob),
        Some(json!({"visibility": "members"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let v = ok(
        &s,
        "PUT",
        &format!("{p}/visibility"),
        &alice,
        Some(json!({"visibility": "members"})),
    )
    .await;
    assert_eq!(v["visibility"], "members");
    assert_eq!(
        v["members"][0]["role"], "project_owner",
        "restricting makes the caller an owner"
    );

    // Restricted: invisible to non-members everywhere, as if it did not exist.
    assert_eq!(
        call(&s, "GET", &p, Some(&bob), None).await.0,
        StatusCode::NOT_FOUND
    );
    let listed = ok(&s, "GET", &projects, &bob, None).await;
    let titles: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Open study"]);
    assert_eq!(
        call(&s, "GET", &format!("{p}/files"), Some(&bob), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&s, "GET", &format!("{p}/members"), Some(&bob), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        report(bob.clone(), pid.clone()).await,
        StatusCode::NOT_FOUND
    );
    let (st, _) = call(
        &s,
        "POST",
        &format!("{p}/uploads"),
        Some(&bob),
        Some(json!({"file_name": "x.csv", "size": 3})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    // The owner's own work is unaffected.
    assert_eq!(
        report(alice.clone(), pid.clone()).await,
        StatusCode::CREATED
    );

    // A read-only member sees the project but cannot change its content.
    let (st, r) = call(
        &s,
        "PUT",
        &format!("{p}/members"),
        Some(&alice),
        Some(json!({"email": "nobody@example.org", "role": "researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
    let (st, _) = call(
        &s,
        "PUT",
        &format!("{p}/members"),
        Some(&alice),
        Some(json!({"email": "pa-bob@example.org", "role": "admin"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    ok(
        &s,
        "PUT",
        &format!("{p}/members"),
        &alice,
        Some(json!({"email": "PA-Bob@example.org", "role": "read_only"})),
    )
    .await;
    assert_eq!(
        call(&s, "GET", &p, Some(&bob), None).await.0,
        StatusCode::OK
    );
    let listed = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/reports"),
        &bob,
        None,
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 1, "reads work");
    assert_eq!(
        report(bob.clone(), pid.clone()).await,
        StatusCode::FORBIDDEN
    );
    let (st, _) = call(
        &s,
        "POST",
        &format!("{p}/uploads"),
        Some(&bob),
        Some(json!({"file_name": "x.csv", "size": 3})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // …nor manage access.
    let (st, _) = call(
        &s,
        "PUT",
        &format!("{p}/members"),
        Some(&bob),
        Some(json!({"email": "pa-carol@example.org", "role": "researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        call(&s, "GET", &p, Some(&carol), None).await.0,
        StatusCode::NOT_FOUND
    );

    // Promoted to researcher: can write. Project roles never extend the tenant role.
    let v = ok(
        &s,
        "PUT",
        &format!("{p}/members"),
        &alice,
        Some(json!({"email": "pa-bob@example.org", "role": "researcher"})),
    )
    .await;
    assert_eq!(v["members"].as_array().unwrap().len(), 2);
    assert_eq!(report(bob.clone(), pid.clone()).await, StatusCode::CREATED);
    let me = ok(&s, "GET", &format!("{p}/members"), &bob, None).await;
    assert_eq!(
        (me["my_role"].as_str(), me["can_manage"].as_bool()),
        (Some("researcher"), Some(false))
    );

    // Removed: invisible again; the open project is untouched throughout.
    let bob_id = v["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["email"] == "pa-bob@example.org")
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(&s, "DELETE", &format!("{p}/members/{bob_id}"), &alice, None).await;
    assert_eq!(
        call(&s, "GET", &p, Some(&bob), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(report(bob.clone(), oid.clone()).await, StatusCode::CREATED);

    // Back to the workspace: visible again; audited.
    ok(
        &s,
        "PUT",
        &format!("{p}/visibility"),
        &alice,
        Some(json!({"visibility": "tenant"})),
    )
    .await;
    assert_eq!(
        call(&s, "GET", &p, Some(&carol), None).await.0,
        StatusCode::OK
    );
    let audit = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=100"),
        &alice,
        None,
    )
    .await;
    let actions: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for a in [
        "project.visibility",
        "project_member.set",
        "project_member.remove",
    ] {
        assert!(actions.contains(&a), "{a} not audited");
    }
}
