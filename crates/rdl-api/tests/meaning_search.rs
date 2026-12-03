//! US-5.6 / TD-068: dataset search by meaning, through a stand-in
//! embeddings server. Tables are found by what they are about, not only by
//! their words; only metadata is sent, never for restricted tables or
//! sensitive columns, and only for tenants that turned AI on.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::Request;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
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

async fn ok(s: &AppState, method: &str, path: &str, tok: &str, body: Option<Value>) -> Value {
    let (st, v) = call(s, method, path, Some(tok), body).await;
    assert!(st.is_success(), "{method} {path}: {st} {v}");
    v
}

async fn upload(s: &AppState, tok: &str, tid: &str, pid: &str, name: &str, csv: &str) {
    let sess = ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        tok,
        Some(json!({"file_name": name, "size": csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(csv.as_bytes().to_vec()))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        tok,
        None,
    )
    .await;
}

/// Topics the stand-in model knows; a text's vector counts its words per topic.
const TOPICS: &[&[&str]] = &[
    &[
        "pupil", "pupils", "student", "students", "school", "learner", "grade", "exam",
    ],
    &[
        "hospital",
        "patient",
        "patients",
        "admission",
        "admissions",
        "ward",
        "clinic",
        "discharge",
    ],
    &[
        "rainfall",
        "weather",
        "temperature",
        "climate",
        "precipitation",
    ],
];

fn vector(text: &str) -> Vec<f32> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .collect();
    let mut v: Vec<f32> = TOPICS
        .iter()
        .map(|t| words.iter().filter(|w| t.contains(&w.as_str())).count() as f32)
        .collect();
    v.push(0.05); // never a zero vector
    v
}

/// An OpenAI-style `/v1/embeddings` server that keeps every text it was sent.
async fn stand_in(seen: Arc<Mutex<Vec<String>>>, up: Arc<Mutex<bool>>) -> String {
    let app = axum::Router::new().route(
        "/v1/embeddings",
        axum::routing::post(move |axum::Json(b): axum::Json<Value>| {
            let (seen, up) = (seen.clone(), up.clone());
            async move {
                if !*up.lock().unwrap() {
                    return (
                        axum::http::StatusCode::SERVICE_UNAVAILABLE,
                        axum::Json(json!({"error": {"message": "down"}})),
                    );
                }
                assert_eq!(b["model"], "embed-small");
                let input: Vec<String> = b["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t.as_str().unwrap().to_string())
                    .collect();
                seen.lock().unwrap().extend(input.iter().cloned());
                // Listed in reverse: the client must order them by index.
                let data: Vec<Value> = input
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(i, t)| json!({"index": i, "embedding": vector(t)}))
                    .collect();
                (
                    axum::http::StatusCode::OK,
                    axum::Json(json!({ "data": data })),
                )
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn datasets_are_found_by_meaning_within_the_ai_policy() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let up = Arc::new(Mutex::new(true));
    let url = stand_in(seen.clone(), up.clone()).await;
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
        base_url: url,
        model: "chat".into(),
        api_key: None,
        embedding_model: Some("embed-small".into()),
        timeout_secs: 5,
    };
    let s = AppState::new(t.db.clone(), settings)
        .unwrap()
        .with_lake(Some(lake.clone()));
    let work = || {
        let (t, s, lake) = (t.worker.clone(), s.clone(), lake.clone());
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("meaning"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake);
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    let alice = token("ms-alice");
    let tid = ok(&s, "GET", "/v1/me", &alice, None).await["personal_tenant_id"]
        .as_str()
        .unwrap()
        .to_string();
    let wid = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        &alice,
        None,
    )
    .await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pid = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &alice,
        Some(json!({"title": "Study"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    upload(
        &s,
        &alice,
        &tid,
        &pid,
        "enrolment.csv",
        "learner_id,grade,home_postcode\n1,7,AB1\n",
    )
    .await;
    upload(
        &s,
        &alice,
        &tid,
        &pid,
        "admissions.csv",
        "patient_id,ward\n1,A\n",
    )
    .await;
    upload(
        &s,
        &alice,
        &tid,
        &pid,
        "secret.csv",
        "student_id,exam\n1,90\n",
    )
    .await;
    work().await;
    let tables = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        &alice,
        None,
    )
    .await;
    let id_of = |alias: &str| {
        tables
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["alias"] == alias)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (enrolment, admissions, secret) =
        (id_of("enrolment"), id_of("admissions"), id_of("secret"));
    // A restricted table, and a sensitive column on another.
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/tables/{secret}/classification"),
        &alice,
        Some(json!({"sensitivity": "restricted", "note": "exam results"})),
    )
    .await;
    ok(&s, "PUT", &format!("/v1/tenants/{tid}/tables/{enrolment}/classification"), &alice,
       Some(json!({"sensitivity": "confidential", "sensitive_columns": ["home_postcode"], "note": "addresses"}))).await;

    let search = |q: &str| {
        let (s, alice, tid) = (s.clone(), alice.clone(), tid.clone());
        let q = q.to_string();
        async move {
            ok(
                &s,
                "GET",
                &format!("/v1/tenants/{tid}/datasets/search?q={q}"),
                &alice,
                None,
            )
            .await
        }
    };
    let ids = |hits: &Value| -> Vec<String> {
        hits.as_array()
            .unwrap()
            .iter()
            .map(|h| h["table_id"].as_str().unwrap().to_string())
            .collect()
    };

    // AI off: words only, nothing is sent.
    assert_eq!(ids(&search("pupils").await), Vec::<String>::new());
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(
        ok(&s, "GET", "/v1/features", &alice, None).await["meaning_search"],
        true
    );

    // AI on: "pupils" finds the enrolment table by meaning (no shared word).
    ok(&s, "PUT", &format!("/v1/tenants/{tid}/ai/policy"), &alice,
       Some(json!({"enabled": true, "allow_sample_values": false, "runs_per_day": null, "provider": null}))).await;
    let hits = search("pupils").await;
    assert_eq!(ids(&hits), vec![enrolment.clone()], "{hits}");
    assert!(hits[0]["similarity"].as_f64().unwrap() > 0.9);
    assert_eq!(hits[0]["matched_columns"], json!([]));
    // Only metadata of visible tables went out: the restricted table and the
    // sensitive column did not; the search itself did.
    {
        let sent = seen.lock().unwrap();
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert!(
            sent.iter()
                .any(|t| t.contains("learner id") && t.contains("grade"))
        );
        assert!(!sent.iter().any(|t| t.contains("postcode")), "{sent:?}");
        assert!(
            !sent
                .iter()
                .any(|t| t.contains("secret") || t.contains("exam")),
            "{sent:?}"
        );
        assert_eq!(sent.last().unwrap(), "pupils");
    }
    // A word match and a meaning match are blended; a word match keeps its rank.
    let hits = search("ward").await;
    assert_eq!(ids(&hits)[0], admissions, "{hits}");
    assert!(
        hits[0]["matched_columns"]
            .as_array()
            .unwrap()
            .contains(&json!("ward"))
    );
    assert!(hits[0]["similarity"].is_number());
    // Unrelated searches find nothing by meaning.
    assert_eq!(ids(&search("rainfall").await), Vec::<String>::new());

    // Unchanged tables are not sent again; a changed one is.
    seen.lock().unwrap().clear();
    search("hospital").await;
    assert_eq!(*seen.lock().unwrap(), vec!["hospital".to_string()]);
    ok(
        &s,
        "PATCH",
        &format!("/v1/tenants/{tid}/tables/{admissions}"),
        &alice,
        Some(json!({"description": "Hospital admissions by ward"})),
    )
    .await;
    seen.lock().unwrap().clear();
    let hits = search("clinic").await;
    assert_eq!(ids(&hits), vec![admissions.clone()]);
    assert_eq!(seen.lock().unwrap().len(), 2);

    // The provider down: words still work.
    *up.lock().unwrap() = false;
    let hits = search("ward").await;
    assert_eq!(ids(&hits), vec![admissions.clone()]);
    assert!(hits[0]["similarity"].is_null());

    // Embeddings are audited by count, never with the text.
    let n: Vec<Value> = sqlx::query_scalar(
        "SELECT metadata FROM audit_events WHERE action = 'ai.embed_tables' ORDER BY occurred_at",
    )
    .fetch_all(t.admin.pool())
    .await
    .unwrap();
    assert_eq!(
        n,
        vec![
            json!({"model": "openai-compatible:embed-small", "tables": 2}),
            json!({"model": "openai-compatible:embed-small", "tables": 1})
        ]
    );
}
