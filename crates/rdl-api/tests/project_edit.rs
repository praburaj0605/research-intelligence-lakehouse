//! US-3.1: editing a project's details, with the same write rules as its
//! content: a writing role, read-only while archived, invisible elsewhere.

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
async fn project_details_are_edited_with_the_write_rules() {
    let s = common::state_with(dev_auth()).await;
    let (alice, bob, carol, eve) = (
        token("pe-alice"),
        token("pe-bob"),
        token("pe-carol"),
        token("pe-eve"),
    );
    let tid = ok(
        &s,
        "POST",
        "/v1/tenants",
        &alice,
        Some(json!({"name": "Lab"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (who, role) in [("pe-bob", "researcher"), ("pe-carol", "read_only")] {
        let body = json!({"email": format!("{who}@example.org"), "role": role});
        assert_eq!(
            call(
                &s,
                "POST",
                &format!("/v1/tenants/{tid}/members"),
                Some(&alice),
                Some(body)
            )
            .await
            .0,
            StatusCode::ACCEPTED
        );
    }
    ok(&s, "GET", "/v1/me", &bob, None).await;
    ok(&s, "GET", "/v1/me", &carol, None).await;
    ok(&s, "GET", "/v1/me", &eve, None).await;
    let wid = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        &alice,
        Some(json!({"name": "Main"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let created = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &alice,
        Some(json!({"title": "Cohort", "tags": ["pilot"]})),
    )
    .await;
    let p = format!(
        "/v1/tenants/{tid}/projects/{}",
        created["id"].as_str().unwrap()
    );
    let edit = json!({"title": "  Cohort 2026 ", "description": "Readmissions after discharge", "domain": "Health",
                      "questions": ["Who is readmitted within 30 days?"], "tags": ["pilot", "hospital"]});

    // A researcher in the organisation edits it; the result is trimmed and saved.
    let v = ok(&s, "PUT", &p, &bob, Some(edit.clone())).await;
    assert_eq!(
        (v["title"].clone(), v["domain"].clone()),
        (json!("Cohort 2026"), json!("Health"))
    );
    assert_eq!(
        ok(&s, "GET", &p, &alice, None).await["questions"],
        json!(["Who is readmitted within 30 days?"])
    );

    // Read-only members, other organisations and bad input are refused.
    assert_eq!(
        call(&s, "PUT", &p, Some(&carol), Some(edit.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let other = p.replace(
        &tid,
        ok(&s, "GET", "/v1/me", &eve, None).await["personal_tenant_id"]
            .as_str()
            .unwrap(),
    );
    assert!(matches!(
        call(&s, "PUT", &other, Some(&eve), Some(edit.clone()))
            .await
            .0,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
    let mut blank = edit.clone();
    blank["title"] = json!("   ");
    assert_eq!(
        call(&s, "PUT", &p, Some(&bob), Some(blank)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // A restricted project's read-only member cannot edit it either (checked by the database).
    ok(
        &s,
        "PUT",
        &format!("{p}/visibility"),
        &alice,
        Some(json!({"visibility": "members"})),
    )
    .await;
    ok(
        &s,
        "PUT",
        &format!("{p}/members"),
        &alice,
        Some(json!({"email": "pe-bob@example.org", "role": "read_only"})),
    )
    .await;
    assert_eq!(
        call(&s, "PUT", &p, Some(&bob), Some(edit.clone())).await.0,
        StatusCode::FORBIDDEN
    );
    ok(
        &s,
        "PUT",
        &format!("{p}/visibility"),
        &alice,
        Some(json!({"visibility": "tenant"})),
    )
    .await;

    // An archived project is read-only; restored, it can be edited again.
    ok(&s, "POST", &format!("{p}/archive"), &alice, None).await;
    let mut late = edit.clone();
    late["title"] = json!("Late change");
    assert_eq!(
        call(&s, "PUT", &p, Some(&alice), Some(late.clone()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    ok(&s, "POST", &format!("{p}/restore"), &alice, None).await;
    assert_eq!(
        ok(&s, "PUT", &p, &alice, Some(late)).await["title"],
        "Late change"
    );

    // Each edit is audited with the fields that changed.
    let audit = ok(&s, "GET", &format!("/v1/tenants/{tid}/audit"), &alice, None).await;
    let edits: Vec<Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "project.update" && e["outcome"] == "success")
        .map(|e| e["metadata"]["changed"].clone())
        .collect();
    assert_eq!(
        edits,
        [
            json!(["title"]),
            json!(["title", "description", "domain", "questions", "tags"])
        ],
        "newest first"
    );
}
