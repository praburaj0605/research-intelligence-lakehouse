//! US-10.1: sensitivity labels, steward review, and what they enforce.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use std::sync::Arc;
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

fn plan(sql: &str) -> String {
    json!({"category": "descriptive", "understanding": "u", "datasets": ["visits"], "steps": ["s"], "assumptions": [],
           "sql": sql, "expected_output": "", "limitations": [], "needs_clarification": ""}).to_string()
}

#[tokio::test]
async fn labels_are_set_by_stewards_and_limit_exports_and_ai() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut settings = (*base.settings).clone();
    settings.ai = rdl_ai::AiSettings::OpenaiCompatible {
        embedding_model: None,
        base_url: "http://unused".into(),
        model: "m".into(),
        api_key: None,
        timeout_secs: 1,
    };
    let s = AppState::new(t.db.clone(), settings)
        .unwrap()
        .with_lake(Some(lake.clone()));
    let (alice, bob, sue) = (token("sl-alice"), token("sl-bob"), token("sl-sue"));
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
    for (who, role) in [("sl-bob", "researcher"), ("sl-sue", "data_steward")] {
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&alice),
            Some(json!({"email": format!("{who}@example.org"), "role": role})),
        )
        .await;
    }
    ok(&s, "GET", "/v1/me", &bob, None).await;
    ok(&s, "GET", "/v1/me", &sue, None).await;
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
    let pid = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &bob,
        Some(json!({"title": "Visits"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Data with a personal column.
    let csv =
        b"school,score,email\nNorth,70,a@x.org\nNorth,90,b@x.org\nSouth,64,c@x.org\n".to_vec();
    let sess = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        &bob,
        Some(json!({"file_name": "visits.csv", "size": csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {bob}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(csv))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        &bob,
        None,
    )
    .await;
    let llm = rdl_ai::Scripted::new([
        plan("SELECT email, score FROM visits"),
        plan("SELECT * FROM visits"),
    ]);
    let work = |llm: Arc<rdl_ai::Scripted>| {
        let (t, s, lake) = (t.worker.clone(), s.clone(), lake.clone());
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("sl"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
            rdl_lake::runs::register(
                &mut w,
                s.storage.clone(),
                lake.clone(),
                rdl_lake::query::QueryLimits::default(),
            );
            rdl_ai::copilot::register(
                &mut w,
                rdl_ai::Copilot {
                    llm,
                    lake,
                    limits: rdl_ai::CopilotLimits::default(),
                    statistics: false,
                    alternatives: Default::default(),
                },
            );
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    work(llm.clone()).await;
    let tables = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        &bob,
        None,
    )
    .await;
    let table_id = tables[0]["id"].as_str().unwrap().to_string();
    assert_eq!(tables[0]["sensitivity"], "internal");
    let curl = format!("/v1/tenants/{tid}/tables/{table_id}/classification");

    // A suggestion from column names; only stewards and admins decide.
    let v = ok(&s, "GET", &curl, &bob, None).await;
    assert_eq!(
        (
            v["suggested_sensitivity"].as_str(),
            v["can_classify"].as_bool()
        ),
        (Some("sensitive"), Some(false))
    );
    assert_eq!(v["suggested_sensitive_columns"], json!(["email"]));
    let body = json!({"sensitivity": "sensitive", "sensitive_columns": ["email"], "note": "Contains student emails."});
    assert_eq!(
        call(&s, "PUT", &curl, Some(&bob), Some(body.clone()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (st, _) = call(
        &s,
        "PUT",
        &curl,
        Some(&sue),
        Some(json!({"sensitivity": "secret"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = call(
        &s,
        "PUT",
        &curl,
        Some(&sue),
        Some(json!({"sensitivity": "sensitive", "sensitive_columns": ["phone"]})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::UNPROCESSABLE_ENTITY,
        "flagged columns must exist"
    );
    let v = ok(&s, "PUT", &curl, &sue, Some(body)).await;
    assert_eq!(v["table"]["sensitivity"], "sensitive");
    assert!(v["table"]["classified_by"].is_string() && v["table"]["classified_at"].is_string());

    // Sensitive data can be analysed here but not downloaded.
    let (st, qr) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&bob),
        Some(json!({"sql": "SELECT school, score FROM visits"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{qr}");
    work(llm.clone()).await;
    let (st, r) = call(
        &s,
        "GET",
        &format!(
            "/v1/tenants/{tid}/query-runs/{}/results",
            qr["id"].as_str().unwrap()
        ),
        Some(&bob),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    let (st, r) = call(
        &s,
        "GET",
        &format!(
            "/v1/tenants/{tid}/query-runs/{}/results.csv",
            qr["id"].as_str().unwrap()
        ),
        Some(&bob),
        None,
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("export_blocked")),
        "{r}"
    );

    // The copilot never sees the flagged column, and SQL reading it is refused.
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/ai/policy"),
        &alice,
        Some(json!({"enabled": true, "allow_sample_values": true, "runs_per_day": null})),
    )
    .await;
    let run = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/copilot"),
        &bob,
        Some(json!({"question": "Which school scores higher?"})),
    )
    .await;
    work(llm.clone()).await;
    let run = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/copilot/{}", run["id"].as_str().unwrap()),
        &bob,
        None,
    )
    .await;
    assert_eq!(run["status"], "failed", "{run}");
    let prompts: Vec<String> = llm
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.user.clone())
        .collect();
    assert!(
        prompts[0].contains("sensitive column(s) withheld"),
        "{}",
        prompts[0]
    );
    assert!(
        !prompts[0].contains("email") && !prompts[0].contains("a@x.org"),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[1].contains("marked sensitive"),
        "the repair prompt names the refusal: {}",
        prompts[1]
    );

    // Restricted: not even listed for the model.
    ok(
        &s,
        "PUT",
        &curl,
        &alice,
        Some(json!({"sensitivity": "restricted", "sensitive_columns": []})),
    )
    .await;
    let llm2 = rdl_ai::Scripted::new([
        plan("SELECT school FROM visits"),
        plan("SELECT school FROM visits"),
    ]);
    let run = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/copilot"),
        &bob,
        Some(json!({"question": "Schools?"})),
    )
    .await;
    work(llm2.clone()).await;
    let run = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/copilot/{}", run["id"].as_str().unwrap()),
        &bob,
        None,
    )
    .await;
    assert_eq!(
        run["status"], "failed",
        "a restricted table cannot be queried for a model: {run}"
    );
    let p0 = llm2.seen.lock().unwrap()[0].user.clone();
    assert!(
        p0.contains("1 restricted table(s) are not available") && !p0.contains("Table visits"),
        "{p0}"
    );

    // Confidential: downloads allowed, audited with the label.
    ok(
        &s,
        "PUT",
        &curl,
        &sue,
        Some(json!({"sensitivity": "confidential"})),
    )
    .await;
    let req = Request::builder()
        .uri(format!(
            "/v1/tenants/{tid}/query-runs/{}/results.csv",
            qr["id"].as_str().unwrap()
        ))
        .header("authorization", format!("Bearer {bob}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        rdl_api::app(s.clone()).oneshot(req).await.unwrap().status(),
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
    let ev = audit["events"].as_array().unwrap();
    let classify = |outcome: &str| {
        ev.iter()
            .filter(|e| e["action"] == "dataset.classify" && e["outcome"] == outcome)
            .count()
    };
    assert_eq!(classify("success"), 3);
    assert_eq!(classify("denied"), 1, "the researcher's attempt is audited");
    assert!(ev.iter().any(|e| e["action"] == "query.export"
        && e["outcome"] == "success"
        && e["metadata"]["sensitivity"] == "confidential"));
    assert!(ev.iter().any(|e| e["action"] == "query.export"
        && e["outcome"] == "failure"
        && e["metadata"]["label"] == "sensitive"));
}
