//! TD-067: sharing a final report beyond its project. Members of the
//! organisation open it by link; links for anyone exist only where the
//! deployment allows them, are made by admins and stewards, and close when
//! revoked or expired.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use tower::ServiceExt;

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

/// A GET with an optional bearer token: status, content type, body.
async fn get(s: &AppState, uri: &str, tok: Option<&str>) -> (StatusCode, String, Vec<u8>) {
    let mut req = Request::builder().uri(uri);
    if let Some(t) = tok {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    let res = rdl_api::app(s.clone())
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let st = res.status();
    let ct = res
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let csp = res
        .headers()
        .get("content-security-policy")
        .map(|v| v.to_str().unwrap().to_string());
    if st.is_success() {
        assert!(csp.unwrap().contains("sandbox"), "shared pages run nothing");
    }
    let body = axum::body::to_bytes(res.into_body(), 16 << 20)
        .await
        .unwrap()
        .to_vec();
    (st, ct, body)
}

#[tokio::test]
async fn final_reports_are_shared_by_link_within_the_rules() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let (alice, bob, carol, eve) = (
        token("rs-alice"),
        token("rs-bob"),
        token("rs-carol"),
        token("rs-eve"),
    );
    let tid = ok(
        &base,
        "POST",
        "/v1/tenants",
        &alice,
        Some(json!({"name": "Lab"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (who, role) in [("rs-bob", "researcher"), ("rs-carol", "read_only")] {
        let body = json!({"email": format!("{who}@example.org"), "role": role});
        let (st, _) = call(
            &base,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&alice),
            Some(body),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    for tok in [&bob, &carol, &eve] {
        ok(&base, "GET", "/v1/me", tok, None).await;
    }
    let wid = ok(
        &base,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        &alice,
        Some(json!({"name": "Main"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pid = ok(
        &base,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &alice,
        Some(json!({"title": "Cohort"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Restricted to its members: Carol is in the organisation but not the project.
    ok(
        &base,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{pid}/visibility"),
        &alice,
        Some(json!({"visibility": "members"})),
    )
    .await;
    let rid = ok(
        &base,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/reports"),
        &alice,
        Some(json!({"title": "Findings"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let url = format!("/v1/tenants/{tid}/reports/{rid}");
    ok(&base, "PUT", &url, &alice, Some(json!({"title": "Findings", "blocks": [{"type": "text", "heading": "Summary", "body": "Readmissions fell."}]}))).await;
    let shares = format!("{url}/shares");
    let org = json!({"audience": "organisation", "expires_in_days": 30});

    // Drafts are not shared; bad input is refused.
    assert_eq!(
        call(&base, "POST", &shares, Some(&alice), Some(org.clone()))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let sha = ok(&base, "POST", &format!("{url}/finalize"), &alice, None).await["document_sha256"]
        .as_str()
        .unwrap()
        .to_string();
    for bad in [
        json!({"audience": "world", "expires_in_days": 30}),
        json!({"audience": "organisation", "expires_in_days": 0}),
        json!({"audience": "organisation", "expires_in_days": 400}),
    ] {
        assert_eq!(
            call(&base, "POST", &shares, Some(&alice), Some(bad))
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    // Carol, read-only and outside the project, cannot share it.
    assert!(matches!(
        call(&base, "POST", &shares, Some(&carol), Some(org.clone()))
            .await
            .0,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));

    // Shared with the organisation: the token is shown once, never listed.
    let made = ok(&base, "POST", &shares, &alice, Some(org.clone())).await;
    let tok = made["token"].as_str().unwrap().to_string();
    assert_eq!(tok.len(), 43);
    let listed = ok(&base, "GET", &shares, &alice, None).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert!(
        !listed.to_string().contains(&tok),
        "the token is not stored or listed"
    );

    // Any member of the organisation opens it, even outside the project; each view is audited.
    let link = format!("/v1/shared/reports/{tok}");
    let (st, ct, html) = get(&base, &link, Some(&carol)).await;
    assert_eq!((st, ct.starts_with("text/html")), (StatusCode::OK, true));
    let html = String::from_utf8(html).unwrap();
    assert!(
        html.contains("Readmissions fell.") && html.contains(&sha),
        "{html}"
    );
    let (st, ct, pdf) = get(&base, &format!("{link}?format=pdf"), Some(&carol)).await;
    assert_eq!((st, ct.as_str()), (StatusCode::OK, "application/pdf"));
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(
        get(&base, &format!("{link}?format=exe"), Some(&carol))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // Outsiders, and anyone without signing in, find nothing.
    assert_eq!(get(&base, &link, Some(&eve)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(get(&base, &link, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        get(&base, &format!("/public/reports/{tok}"), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&base, "/v1/shared/reports/short", Some(&carol)).await.0,
        StatusCode::NOT_FOUND
    );
    let views: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, metadata->>'format' FROM audit_events WHERE action = 'report.view_shared' ORDER BY occurred_at",
    )
    .fetch_all(t.admin.pool())
    .await
    .unwrap();
    assert_eq!(
        views,
        vec![
            ("report.view_shared".into(), "html".into()),
            ("report.view_shared".into(), "pdf".into())
        ]
    );
    assert_eq!(
        ok(&base, "GET", &shares, &alice, None).await[0]["view_count"],
        3
    );

    // Links for anyone are off by default.
    let anyone = json!({"audience": "link", "expires_in_days": 7});
    assert_eq!(
        call(&base, "POST", &shares, Some(&alice), Some(anyone.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    // Where they are on, only admins and data stewards make them.
    let mut settings = (*base.settings).clone();
    settings.reports.public_links = true;
    let s = AppState::new(t.db.clone(), settings).unwrap();
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{pid}/visibility"),
        &alice,
        Some(json!({"visibility": "tenant"})),
    )
    .await;
    assert_eq!(
        call(&s, "POST", &shares, Some(&bob), Some(anyone.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let public = ok(&s, "POST", &shares, &alice, Some(anyone)).await;
    let ptok = public["token"].as_str().unwrap();
    let (st, _, body) = get(&s, &format!("/public/reports/{ptok}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        String::from_utf8(body)
            .unwrap()
            .contains("Readmissions fell.")
    );
    // An organisation link is still not public.
    assert_eq!(
        get(&s, &format!("/public/reports/{tok}"), None).await.0,
        StatusCode::NOT_FOUND
    );

    // Revoked: closed at once, for members too. A read-only member cannot revoke.
    let sid = public["id"].as_str().unwrap();
    let one = format!("{shares}/{sid}");
    assert!(matches!(
        call(&s, "DELETE", &one, Some(&carol), None).await.0,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
    assert_eq!(
        call(&s, "DELETE", &one, Some(&alice), None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        get(&s, &format!("/public/reports/{ptok}"), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&s, &format!("/v1/shared/reports/{ptok}"), Some(&alice))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Expired: closed too.
    sqlx::query("UPDATE report_shares SET expires_at = now() - interval '1 minute', created_at = now() - interval '2 minutes'")
        .execute(t.admin.pool())
        .await
        .unwrap();
    assert_eq!(get(&s, &link, Some(&carol)).await.0, StatusCode::NOT_FOUND);

    // The trail.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE action IN ('report.share', 'report.unshare') AND outcome = 'success' ORDER BY occurred_at",
    )
    .fetch_all(t.admin.pool())
    .await
    .unwrap();
    assert_eq!(actions, ["report.share", "report.share", "report.unshare"]);
}
