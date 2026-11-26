//! M5: statistical runs through the API (real engine when RDL_TEST_STATS_PYTHON is set).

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

async fn upload(s: &AppState, tok: &str, tid: &str, pid: &str, name: &str, csv: &[u8]) {
    let (_, sess) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(tok),
        Some(json!({"file_name": name, "size": csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(csv.to_vec()))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(tok),
        None,
    )
    .await;
}

#[tokio::test]
async fn analyse_rerun_and_export_through_the_api() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let python = std::env::var("RDL_TEST_STATS_PYTHON")
        .ok()
        .filter(|p| !p.is_empty());

    // Disabled by default: the API says so.
    let off = AppState::new(t.db.clone(), (*base.settings).clone())
        .unwrap()
        .with_lake(Some(lake.clone()));
    let (tok, tid, pid) = project(&off, "stats-api").await;
    let body = json!({"analysis": "ttest", "table": "scores", "params": {"value": "score", "group": "school"}});
    let (st, r) = call(
        &off,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/stats-runs"),
        Some(&tok),
        Some(body.clone()),
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::SERVICE_UNAVAILABLE, Some("stats_unavailable"))
    );

    let mut settings = (*base.settings).clone();
    settings.stats = rdl_stats::StatsSettings {
        enabled: true,
        python: python.clone().unwrap_or_else(|| "python3".into()),
        timeout_secs: 120,
        ..Default::default()
    };
    let s = AppState::new(t.db.clone(), settings.clone())
        .unwrap()
        .with_lake(Some(lake.clone()));
    let work = || {
        let (t, s, lake, stats) = (
            t.worker.clone(),
            s.clone(),
            lake.clone(),
            settings.stats.clone(),
        );
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("stats-api"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
            rdl_stats::register(
                &mut w,
                s.storage.clone(),
                lake,
                stats,
                rdl_lake::query::QueryLimits::default(),
            );
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    upload(
        &s,
        &tok,
        &tid,
        &pid,
        "scores.csv",
        b"school,score\nNorth,70\nNorth,90\nNorth,85\nSouth,64\nSouth,71\nSouth,60\n",
    )
    .await;
    work().await;

    // Validation before anything is queued.
    let runs_path = format!("/v1/tenants/{tid}/projects/{pid}/stats-runs");
    let post = |b: Value| call(&s, "POST", &runs_path, Some(&tok), Some(b));
    for (b, why) in [
        (
            json!({"analysis": "exec", "table": "scores", "params": {}}),
            "analysis",
        ),
        (
            json!({"analysis": "ttest", "table": "nope", "params": {"value": "score", "group": "school"}}),
            "No table",
        ),
        (
            json!({"analysis": "ttest", "table": "scores", "params": {"value": "score"}}),
            "group is required",
        ),
        (
            json!({"analysis": "ttest", "table": "scores", "params": {"value": "score", "group": "school"}, "snapshot_id": "123"}),
            "not a version",
        ),
    ] {
        let (st, r) = post(b).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{r}");
        assert!(r["error"]["message"].as_str().unwrap().contains(why), "{r}");
    }

    let (st, run) = post(body.clone()).await;
    assert_eq!(
        (st, run["status"].as_str()),
        (StatusCode::ACCEPTED, Some("queued")),
        "{run}"
    );
    assert_eq!(run["sql_text"], r#"SELECT "score", "school" FROM "scores""#);
    let rid = run["id"].as_str().unwrap().to_string();
    let (bob, _, _) = project(&s, "stats-bob").await;
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/stats-runs/{rid}"),
            Some(&bob),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // A pinned rerun needs a run that has read its data.
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/stats-runs/{rid}/rerun"),
        Some(&tok),
        Some(json!({"data": "pinned"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    if python.is_none() {
        eprintln!("RDL_TEST_STATS_PYTHON not set; skipping the engine part");
        return;
    }
    work().await;
    let (_, run) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/stats-runs/{rid}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["result"]["n"], 6);
    let hash = run["output_sha256"].as_str().unwrap().to_string();
    let (st, re) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/stats-runs/{rid}/rerun"),
        Some(&tok),
        Some(json!({"data": "pinned"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    assert_eq!(re["rerun_of"], rid.as_str());
    assert_eq!(re["pins"], run["snapshots"]);
    work().await;
    let (_, re) = call(
        &s,
        "GET",
        &format!(
            "/v1/tenants/{tid}/stats-runs/{}",
            re["id"].as_str().unwrap()
        ),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(re["output_sha256"], hash.as_str());
    let (_, list) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/stats-runs"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 2);

    // Input export: the exact rows analysed, audited.
    let req = Request::builder()
        .uri(format!("/v1/tenants/{tid}/stats-runs/{rid}/input.csv"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let csv = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    let text = String::from_utf8(csv.to_vec()).unwrap();
    assert_eq!(text.lines().next(), Some("score,school"));
    assert_eq!(text.lines().count(), 7);
    let req = Request::builder()
        .uri(format!("/v1/tenants/{tid}/stats-runs/{rid}/code"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let script = String::from_utf8(
        axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        script.contains(&hash) && script.contains("ANALYSES[\"ttest\"]"),
        "{script}"
    );
}
