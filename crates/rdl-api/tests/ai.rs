//! M4: the copilot through the API (scripted model on the worker).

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
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

async fn project(s: &AppState, sub: &str) -> (String, String, String) {
    let tok = token(sub);
    let (_, me) = call(s, "GET", "/v1/me", Some(&tok), None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let (_, ws) = call(
        s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&tok),
        None,
    )
    .await;
    let wid = ws[0]["id"].as_str().unwrap();
    let (_, p) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&tok),
        Some(json!({"title":"Study"})),
    )
    .await;
    (tok, tid, p["id"].as_str().unwrap().to_string())
}

fn plan(sql: &str) -> String {
    json!({"category": "descriptive", "understanding": "Mean per school", "datasets": ["visits"], "steps": ["group"],
           "assumptions": [], "sql": sql, "expected_output": "", "limitations": [], "needs_clarification": ""}).to_string()
}

#[tokio::test]
async fn ask_plan_approve_answer_through_the_api() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut settings = (*s.settings).clone();
    settings.ai = rdl_ai::AiSettings::OpenaiCompatible {
        embedding_model: None,
        base_url: "http://unused".into(),
        model: "m".into(),
        api_key: None,
        timeout_secs: 1,
    };
    settings.ai_providers.insert(
        "inhouse".into(),
        rdl_ai::AiSettings::OpenaiCompatible {
            embedding_model: None,
            base_url: "http://llm.internal/v1".into(),
            model: "llama".into(),
            api_key: Some("never-shown".into()),
            timeout_secs: 1,
        },
    );
    let s = AppState::new(t.db.clone(), settings)
        .unwrap()
        .with_lake(Some(lake.clone()));
    let (tok, tid, pid) = project(&s, "ai-api").await;

    // US-10.6: the deployment's providers, default first; keys are never shown.
    let (st, providers) = call(&s, "GET", "/v1/ai/providers", Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        providers,
        json!([{"name": null, "label": "openai-compatible:m"}, {"name": "inhouse", "label": "openai-compatible:llama"}])
    );
    assert!(!providers.to_string().contains("never-shown"));
    assert_eq!(
        call(&s, "GET", "/v1/ai/providers", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let policy = |provider: Value| json!({"enabled": false, "allow_sample_values": false, "runs_per_day": null, "provider": provider});
    let (st, p) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/ai/policy"),
        Some(&tok),
        Some(policy(json!("inhouse"))),
    )
    .await;
    assert_eq!(
        (st, p["provider"].clone()),
        (StatusCode::OK, json!("inhouse")),
        "{p}"
    );
    let (st, p) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/ai/policy"),
        Some(&tok),
        Some(policy(json!("nowhere"))),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{p}");

    // Data.
    let csv = b"school,score\nNorth,70\nNorth,90\nSouth,64\n".to_vec();
    let (_, sess) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name":"visits.csv","size":csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(csv))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;

    let sql = "SELECT school, avg(score) AS mean_score FROM visits GROUP BY school ORDER BY school";
    let llm = rdl_ai::Scripted::new([plan(sql), json!({"summary": "North higher", "claims": [{"text": "North averages 80.", "kind": "result", "evidence": ["E1"]}], "limitations": [], "next_steps": []}).to_string()]);
    let work = |llm: Arc<rdl_ai::Scripted>| {
        let (t, s, lake) = (t.worker.clone(), s.clone(), lake.clone());
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("ai"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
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

    // Off by default.
    let ask = |q: &str| json!({ "question": q });
    let (st, r) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/copilot"),
        Some(&tok),
        Some(ask("Which school scores higher?")),
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("ai_disabled"))
    );
    let (st, p) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/ai/policy"),
        Some(&tok),
        Some(json!({"enabled": true, "allow_sample_values": false, "runs_per_day": 5})),
    )
    .await;
    assert_eq!((st, p["enabled"].clone()), (StatusCode::OK, json!(true)));
    // A client that omits the provider gets the deployment default.
    assert_eq!(p["provider"], Value::Null);

    let (st, run) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/copilot"),
        Some(&tok),
        Some(ask("Which school scores higher?")),
    )
    .await;
    assert_eq!(
        (st, run["status"].as_str()),
        (StatusCode::ACCEPTED, Some("planning")),
        "{run}"
    );
    let rid = run["id"].as_str().unwrap().to_string();
    work(llm.clone()).await;
    let (_, run) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/copilot/{rid}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(run["status"], "awaiting_approval", "{run}");
    assert_eq!(run["sql_text"], sql);

    // An edited SQL is validated like any other query.
    let (st, r) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/copilot/{rid}/approve"),
        Some(&tok),
        Some(json!({"sql": "DELETE FROM visits"})),
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("query_forbidden"))
    );
    let (st, r) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/copilot/{rid}/approve"),
        Some(&tok),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (st, r["status"].as_str()),
        (StatusCode::OK, Some("executing")),
        "{r}"
    );
    work(llm.clone()).await;
    let (_, run) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/copilot/{rid}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["answer"]["verified"], true);
    assert_eq!(run["answer"]["claims"][0]["text"], "North averages 80.");
    let (_, steps): (StatusCode, Value) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/copilot/{rid}/steps"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(steps.as_array().unwrap().len(), 6);
    let (_, runs) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/copilot"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(runs.as_array().unwrap().len(), 1);

    // Another tenant: nothing.
    let (tb, _, _) = project(&s, "ai-bob").await;
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/copilot/{rid}"),
            Some(&tb),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // EN-4.4: usage per provider and model, for admins.
    let (st, usage) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/ai/usage?days=7"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{usage}");
    let total = |k: &str| {
        usage
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[k].as_i64().unwrap())
            .sum::<i64>()
    };
    assert!(total("runs") >= 1 && total("calls") >= 2, "{usage}");
    assert!(
        usage
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["model"].is_string()),
        "model calls carry the model: {usage}"
    );

    // Without a provider the API says so.
    let no_ai = AppState::new(
        t.db.clone(),
        (*common::state_with(dev_auth()).await.settings).clone(),
    )
    .unwrap()
    .with_lake(Some(lake));
    let (st, r) = call(
        &no_ai,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/copilot"),
        Some(&tok),
        Some(ask("q")),
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::SERVICE_UNAVAILABLE, Some("ai_unavailable"))
    );
}

/// EN-4.4: an admin checks that a provider answers; keys never appear.
#[tokio::test]
async fn admins_test_a_provider() {
    use axum::routing::post;
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        post(|| async { axum::Json(json!({"model": "llama-served", "choices": [{"message": {"content": "{\"ok\": true}"}}], "usage": {}})) }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    let (s, t) = common::state_and_db(dev_auth()).await;
    let mut settings = (*s.settings).clone();
    settings.ai_providers.insert(
        "inhouse".into(),
        rdl_ai::AiSettings::OpenaiCompatible {
            embedding_model: None,
            base_url: url,
            model: "llama".into(),
            api_key: Some("never-shown".into()),
            timeout_secs: 5,
        },
    );
    settings.ai_providers.insert(
        "down".into(),
        rdl_ai::AiSettings::OpenaiCompatible {
            embedding_model: None,
            base_url: "http://127.0.0.1:9".into(),
            model: "x".into(),
            api_key: None,
            timeout_secs: 2,
        },
    );
    let s = AppState::new(t.db.clone(), settings).unwrap();
    let (tok, tid, _) = project(&s, "ai-test").await;
    let test = format!("/v1/tenants/{tid}/ai/providers/test");

    let (st, r) = call(
        &s,
        "POST",
        &test,
        Some(&tok),
        Some(json!({"provider": "inhouse"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(
        (r["ok"].as_bool(), r["label"].as_str(), r["model"].as_str()),
        (
            Some(true),
            Some("openai-compatible:llama"),
            Some("llama-served")
        )
    );
    assert!(!r.to_string().contains("never-shown"));

    let (_, r) = call(
        &s,
        "POST",
        &test,
        Some(&tok),
        Some(json!({"provider": "down"})),
    )
    .await;
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("AI provider"), "{r}");
    let (_, r) = call(&s, "POST", &test, Some(&tok), Some(json!({}))).await;
    assert_eq!(
        (r["ok"].as_bool(), r["error"].as_str()),
        (Some(false), Some("the AI provider is not configured"))
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &test,
            Some(&tok),
            Some(json!({"provider": "nowhere"}))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // Only admins: a researcher in an organisation is refused.
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&tok),
        Some(json!({"name": "Uni"})),
    )
    .await;
    let oid = org["id"].as_str().unwrap();
    let member = token("ai-member");
    call(&s, "GET", "/v1/me", Some(&member), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/members"),
        Some(&tok),
        Some(json!({"email": "ai-member@example.org", "role": "researcher"})),
    )
    .await;
    let (_, me) = call(&s, "GET", "/v1/me", Some(&member), None).await;
    assert!(me.to_string().contains(oid), "the researcher joined: {me}");
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{oid}/ai/providers/test"),
            Some(&member),
            Some(json!({}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{oid}/ai/usage"),
            Some(&member),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // Each test is audited.
    let n: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action = 'ai.provider_test'")
            .fetch_one(t.admin.pool())
            .await
            .unwrap();
    assert_eq!(
        n, 3,
        "three tests ran; the unknown provider was refused before calling anything"
    );
}
