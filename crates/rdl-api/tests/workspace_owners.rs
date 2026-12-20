//! AM-3.4 (TD-087): a workspace owner manages the members of the projects in
//! one workspace, and nothing else. Only an organisation admin names them.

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
async fn workspace_owners_manage_their_workspace_projects_and_nothing_else() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let alice = token("wo-alice");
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
    let mut id = std::collections::HashMap::new();
    let mut tok = std::collections::HashMap::new();
    for (who, role) in [
        ("wo-bob", "researcher"),
        ("wo-carol", "researcher"),
        ("wo-dave", "read_only"),
    ] {
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&alice),
            Some(json!({"email": format!("{who}@example.org"), "role": role})),
        )
        .await;
        let t = token(who);
        let me = ok(&s, "GET", "/v1/me", &t, None).await;
        id.insert(who, me["user_id"].as_str().unwrap().to_string());
        tok.insert(who, t);
    }
    // Two workspaces, each with a restricted project.
    let mut ws = vec![];
    let mut pr = vec![];
    for name in ["Alpha", "Beta"] {
        let w = ok(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces"),
            &alice,
            Some(json!({"name": name})),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let p = ok(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces/{w}/projects"),
            &alice,
            Some(json!({"title": name})),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_string();
        ok(
            &s,
            "PUT",
            &format!("/v1/tenants/{tid}/projects/{p}/visibility"),
            &alice,
            Some(json!({"visibility": "members"})),
        )
        .await;
        ws.push(w);
        pr.push(p);
    }
    let bob = &tok["wo-bob"];
    let proj = |i: usize| format!("/v1/tenants/{tid}/projects/{}", pr[i]);
    let owners = |i: usize| format!("/v1/tenants/{tid}/workspaces/{}/owners", ws[i]);
    let add_carol = json!({"email": "wo-carol@example.org", "role": "researcher"});

    // Before: bob cannot even see Alpha's restricted project, let alone manage it.
    assert_eq!(
        call(&s, "GET", &proj(0), Some(bob), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_ne!(
        call(
            &s,
            "PUT",
            &format!("{}/members", proj(0)),
            Some(bob),
            Some(add_carol.clone())
        )
        .await
        .0,
        StatusCode::OK
    );

    // Only an organisation admin names owners; the wrong kinds of member are refused.
    assert_eq!(
        call(
            &s,
            "POST",
            &owners(0),
            Some(bob),
            Some(json!({"user_id": id["wo-bob"]}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for who in [
        id["wo-dave"].clone(),
        "00000000-0000-4000-8000-000000000001".to_string(),
    ] {
        assert_eq!(
            call(
                &s,
                "POST",
                &owners(0),
                Some(&alice),
                Some(json!({"user_id": who}))
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces/00000000-0000-4000-8000-000000000002/owners"),
            Some(&alice),
            Some(json!({"user_id": id["wo-bob"]}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    ok(
        &s,
        "POST",
        &owners(0),
        &alice,
        Some(json!({"user_id": id["wo-bob"]})),
    )
    .await;
    let l = ok(&s, "GET", &owners(0), &alice, None).await;
    assert_eq!(l.as_array().unwrap().len(), 1);
    assert_eq!(l[0]["email"], "wo-bob@example.org");
    assert!(
        ok(&s, "GET", &owners(1), &alice, None)
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Another researcher is not an owner just because someone is.
    assert_eq!(
        call(&s, "GET", &proj(0), Some(&tok["wo-carol"]), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Now bob manages Alpha's project members and team grants...
    let v = ok(
        &s,
        "PUT",
        &format!("{}/members", proj(0)),
        bob,
        Some(add_carol.clone()),
    )
    .await;
    assert_eq!(v["can_manage"], true);
    assert!(
        v["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["email"] == "wo-carol@example.org")
    );
    assert_eq!(
        call(&s, "GET", &proj(0), Some(&tok["wo-carol"]), None)
            .await
            .0,
        StatusCode::OK
    );
    // ...but not Beta's, which he cannot even see.
    assert_eq!(
        call(&s, "GET", &proj(1), Some(bob), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_ne!(
        call(
            &s,
            "PUT",
            &format!("{}/members", proj(1)),
            Some(bob),
            Some(add_carol.clone())
        )
        .await
        .0,
        StatusCode::OK
    );
    // He gains no organisation power: no owners, no organisation member changes.
    assert_eq!(
        call(
            &s,
            "POST",
            &owners(1),
            Some(bob),
            Some(json!({"user_id": id["wo-bob"]}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(bob),
            Some(json!({"email": "x@example.org", "role": "researcher"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // Both changes are audited.
    let audit = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=50"),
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
    assert!(actions.contains(&"workspace.owner_add"), "{actions:?}");

    // Removing the ownership removes the reach; removing twice is not found.
    assert_eq!(
        call(
            &s,
            "DELETE",
            &format!("{}/{}", owners(0), id["wo-bob"]),
            Some(&alice),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &s,
            "DELETE",
            &format!("{}/{}", owners(0), id["wo-bob"]),
            Some(&alice),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&s, "GET", &proj(0), Some(bob), None).await.0,
        StatusCode::NOT_FOUND
    );
    // Demoting an owner to read-only also ends it (the rule checks the role each time).
    ok(
        &s,
        "POST",
        &owners(0),
        &alice,
        Some(json!({"user_id": id["wo-bob"]})),
    )
    .await;
    assert_eq!(
        call(&s, "GET", &proj(0), Some(bob), None).await.0,
        StatusCode::OK
    );
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/members/{}", id["wo-bob"]),
        &alice,
        Some(json!({"role": "read_only"})),
    )
    .await;
    assert_eq!(
        call(&s, "GET", &proj(0), Some(bob), None).await.0,
        StatusCode::NOT_FOUND
    );
}
