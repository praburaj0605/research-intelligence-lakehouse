//! US-3.2: a project's research design: hypotheses, variables, notes and
//! milestones, validated per kind, with evidence from the same project only.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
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

async fn project(s: &AppState, sub: &str) -> (String, String, String) {
    let tok = token(sub);
    let me = ok(s, "GET", "/v1/me", &tok, None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let wid = ok(
        s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        &tok,
        None,
    )
    .await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pid = ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &tok,
        Some(json!({"title": "Study"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    (tok, tid, pid)
}

#[tokio::test]
async fn research_design_items_are_validated_scoped_and_audited() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let (tok, tid, pid) = project(&s, "design-alice").await;
    let p = format!("/v1/tenants/{tid}/projects/{pid}");
    let report = ok(
        &s,
        "POST",
        &format!("{p}/reports"),
        &tok,
        Some(json!({"title": "Findings"})),
    )
    .await;
    let rid = report["id"].as_str().unwrap();

    // One of each kind; unknown fields are dropped, text is trimmed.
    let (st, h) = call(&s, "POST", &format!("{p}/design"), Some(&tok), Some(json!({
        "kind": "hypothesis", "title": "Mentoring raises attendance",
        "details": {"rationale": " prior studies ", "proposed_test": "two-sample t-test", "unknown": 1,
                    "evidence": [{"kind": "report", "id": rid, "note": "see section 2"}]}
    }))).await;
    assert_eq!(st, StatusCode::CREATED, "{h}");
    assert_eq!(h["details"]["status"], "unverified");
    assert_eq!(h["details"]["rationale"], "prior studies");
    assert!(h["details"].get("unknown").is_none());
    ok(
        &s,
        "POST",
        &format!("{p}/design"),
        &tok,
        Some(json!({"kind": "variable", "title": "Attendance rate",
        "details": {"role": "outcome", "table": "visits", "column": "rate", "unit": "%"}})),
    )
    .await;
    ok(
        &s,
        "POST",
        &format!("{p}/design"),
        &tok,
        Some(json!({"kind": "note", "title": "Sampling",
        "body": "Schools were sampled by district."})),
    )
    .await;
    ok(
        &s,
        "POST",
        &format!("{p}/design"),
        &tok,
        Some(json!({"kind": "milestone", "title": "Data collection ends",
        "details": {"due_date": "2027-03-31"}})),
    )
    .await;
    let list = ok(&s, "GET", &format!("{p}/design"), &tok, None).await;
    let kinds: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["hypothesis", "variable", "note", "milestone"]);

    // Validation.
    for bad in [
        json!({"kind": "task", "title": "x"}),
        json!({"kind": "note", "title": ""}),
        json!({"kind": "hypothesis", "title": "x", "details": {"status": "proven"}}),
        json!({"kind": "variable", "title": "x", "details": {"role": "target"}}),
        json!({"kind": "milestone", "title": "x", "details": {"due_date": "31/03/2027"}}),
        // Evidence that does not exist in this project.
        json!({"kind": "hypothesis", "title": "x", "details": {"evidence": [{"kind": "report", "id": uuid::Uuid::now_v7()}]}}),
    ] {
        let (st, v) = call(
            &s,
            "POST",
            &format!("{p}/design"),
            Some(&tok),
            Some(bad.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {v}");
    }

    // Update: status changes; the kind cannot.
    let hid = h["id"].as_str().unwrap();
    let item = format!("/v1/tenants/{tid}/design/{hid}");
    let up = ok(
        &s,
        "PUT",
        &item,
        &tok,
        Some(
            json!({"kind": "hypothesis", "title": "Mentoring raises attendance",
        "details": {"status": "supported", "evidence": [{"kind": "report", "id": rid}]}}),
        ),
    )
    .await;
    assert_eq!(up["details"]["status"], "supported");
    let (st, _) = call(
        &s,
        "PUT",
        &item,
        Some(&tok),
        Some(json!({"kind": "note", "title": "x"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // Another tenant: nothing, and its own report cannot be cited here.
    let (bob, btid, bpid) = project(&s, "design-bob").await;
    let (st, _) = call(&s, "GET", &format!("{p}/design"), Some(&bob), None).await;
    assert!(
        matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{st}"
    );
    for (m, body) in [
        ("PUT", Some(json!({"kind": "hypothesis", "title": "taken"}))),
        ("DELETE", None),
    ] {
        let (st, _) = call(
            &s,
            m,
            &format!("/v1/tenants/{btid}/design/{hid}"),
            Some(&bob),
            body,
        )
        .await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "{m}: {st}"
        );
    }
    let (st, v) = call(&s, "POST", &format!("/v1/tenants/{btid}/projects/{bpid}/design"), Some(&bob), Some(json!({
        "kind": "hypothesis", "title": "x", "details": {"evidence": [{"kind": "report", "id": rid}]}}))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // An archived project is read-only: no new items, changes or deletes.
    let note = list[2]["id"].as_str().unwrap();
    ok(&s, "POST", &format!("{p}/archive"), &tok, None).await;
    let (st, _) = call(
        &s,
        "POST",
        &format!("{p}/design"),
        Some(&tok),
        Some(json!({"kind": "note", "title": "late"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = call(
        &s,
        "DELETE",
        &format!("/v1/tenants/{tid}/design/{note}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    ok(&s, "POST", &format!("{p}/restore"), &tok, None).await;
    let (st, _) = call(
        &s,
        "DELETE",
        &format!("/v1/tenants/{tid}/design/{note}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(
        ok(&s, "GET", &format!("{p}/design"), &tok, None)
            .await
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // Every change is audited.
    let audit = ok(&s, "GET", &format!("/v1/tenants/{tid}/audit"), &tok, None).await;
    let count = |a: &str| {
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["action"] == a)
            .count()
    };
    assert_eq!(
        (
            count("design_item.create"),
            count("design_item.update"),
            count("design_item.delete")
        ),
        (4, 1, 1)
    );
}

/// US-3.4: the project's activity, newest first, with who did it; paged;
/// nothing for another tenant.
#[tokio::test]
async fn project_activity_lists_what_was_done_newest_first() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let (tok, tid, pid) = project(&s, "activity-alice").await;
    let p = format!("/v1/tenants/{tid}/projects/{pid}");
    let first = ok(&s, "GET", &format!("{p}/activity"), &tok, None).await;
    assert_eq!(first["events"], json!([]));
    ok(
        &s,
        "POST",
        &format!("{p}/reports"),
        &tok,
        Some(json!({"title": "Findings"})),
    )
    .await;
    ok(
        &s,
        "POST",
        &format!("{p}/design"),
        &tok,
        Some(json!({"kind": "hypothesis", "title": "Mentoring helps"})),
    )
    .await;
    ok(
        &s,
        "POST",
        &format!("{p}/design"),
        &tok,
        Some(json!({"kind": "milestone", "title": "Data collection ends"})),
    )
    .await;

    let page = ok(&s, "GET", &format!("{p}/activity"), &tok, None).await;
    let events = page["events"].as_array().unwrap();
    let seen: Vec<(&str, &str)> = events
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["title"].as_str().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            ("design", "Data collection ends"),
            ("design", "Mentoring helps"),
            ("report", "Findings")
        ]
    );
    assert_eq!(events[0]["status"], "milestone");
    assert!(
        events[0]["actor"]
            .as_str()
            .is_some_and(|a| a.contains("activity-alice")),
        "{}",
        events[0]
    );
    assert_eq!(page["next_before"], Value::Null);

    // Paging: two, then the rest; no event twice.
    let one = ok(&s, "GET", &format!("{p}/activity?limit=2"), &tok, None).await;
    assert_eq!(one["events"].as_array().unwrap().len(), 2);
    let before = one["next_before"].as_str().unwrap().to_string();
    let rest = ok(
        &s,
        "GET",
        &format!("{p}/activity?limit=2&before={}", urlencode(&before)),
        &tok,
        None,
    )
    .await;
    let titles: Vec<&str> = rest["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Findings"]);

    let (bob, _, _) = project(&s, "activity-bob").await;
    let (st, v) = call(&s, "GET", &format!("{p}/activity"), Some(&bob), None).await;
    assert!(
        matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{st} {v}"
    );
    assert!(!v.to_string().contains("Findings"));
}

fn urlencode(v: &str) -> String {
    v.replace(':', "%3A").replace('+', "%2B")
}
