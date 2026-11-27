//! M5: statistical runs end to end through the real Python engine.
//! Needs `RDL_TEST_STATS_PYTHON` (an interpreter with `rdl_stats` installed);
//! the engine-isolation tests run everywhere.

#![allow(clippy::unwrap_used)]

use bytes::Bytes;
use rdl_core::{ProjectId, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::testing::{TestDb, test_db};
use rdl_db::{NewStatsRun, StatsRun};
use rdl_jobs::{Worker, WorkerConfig};
use rdl_lake::query::QueryLimits;
use rdl_lake::{Lake, LakeSettings};
use rdl_stats::{EngineError, EngineOutput, StatsSettings};
use rdl_storage::{ObjectKey, Storage, Zone, sanitize_file_name};
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

fn python() -> Option<String> {
    std::env::var("RDL_TEST_STATS_PYTHON")
        .ok()
        .filter(|p| !p.is_empty())
}

struct Env {
    t: TestDb,
    storage: Storage,
    lake: Lake,
    scope: TenantScope,
    project: ProjectId,
    _dir: tempfile::TempDir,
}

async fn tenant(t: &TestDb, subject: &str) -> (TenantScope, ProjectId) {
    let u =
        t.db.upsert_user(subject, Some(&format!("{subject}@example.org")), None)
            .await
            .unwrap();
    let tenant = t.db.create_org_tenant(UserId(u.id), "Lab").await.unwrap();
    let scope =
        t.db.resolve_scope(UserId(u.id), TenantId(tenant.id))
            .await
            .unwrap()
            .unwrap();
    let ws = t.db.create_workspace(&scope, "Main").await.unwrap();
    let p =
        t.db.create_project(
            &scope,
            WorkspaceId(ws.id),
            rdl_db::NewProject {
                title: "P".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    (scope, ProjectId(p.id))
}

async fn env() -> Env {
    let t = test_db().await;
    let (scope, project) = tenant(&t, "stats-alice").await;
    let dir = tempfile::tempdir().unwrap();
    let lake = LakeSettings::Memory {
        root: dir.path().join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    Env {
        t,
        storage: Storage::memory(),
        lake,
        scope,
        project,
        _dir: dir,
    }
}

async fn upload(e: &Env, name: &str, content: &[u8], target: Option<Uuid>) {
    let s =
        e.t.db
            .create_upload_session_for(
                &e.scope,
                e.project,
                name,
                &sanitize_file_name(name),
                content.len() as i64,
                1,
                target,
            )
            .await
            .unwrap();
    let k = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Quarantine,
        &format!("uploads/{}/{}", s.id, s.file_name),
    )
    .unwrap();
    let w = e
        .storage
        .put(&k, Bytes::copy_from_slice(content))
        .await
        .unwrap();
    e.t.db
        .complete_upload(
            &e.scope,
            &s,
            k.as_str(),
            w.size as i64,
            &w.sha256,
            rdl_ingest::KIND,
        )
        .await
        .unwrap();
}

async fn work(e: &Env, settings: &StatsSettings) {
    let mut w = Worker::new(e.t.worker.clone(), WorkerConfig::new("stats"));
    rdl_ingest::register_with(
        &mut w,
        e.storage.clone(),
        Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_lake::job::register(&mut w, e.storage.clone(), e.lake.clone());
    rdl_stats::register(
        &mut w,
        e.storage.clone(),
        e.lake.clone(),
        settings.clone(),
        QueryLimits::default(),
    );
    while w.run_once().await.unwrap().is_some() {}
}

async fn submit(
    e: &Env,
    analysis: &str,
    params: serde_json::Value,
    pins: serde_json::Value,
    rerun_of: Option<Uuid>,
) -> StatsRun {
    let cols = rdl_stats::input_columns(analysis, &params).unwrap();
    let sql = rdl_stats::input_sql("scores", cols.as_deref());
    e.t.db
        .create_stats_run(
            &e.scope,
            &NewStatsRun {
                project: e.project,
                analysis,
                params: &params,
                table_alias: "scores",
                sql: &sql,
                sql_sha256: &rdl_stats::sha256_hex(sql.as_bytes()),
                pins: &pins,
                seed: 0,
                rerun_of,
            },
        )
        .await
        .unwrap()
}

const WAVE1: &[u8] = b"school,score,hours\nNorth,70,2\nNorth,90,6\nNorth,85,5\nNorth,77,3\nSouth,64,1\nSouth,71,4\nSouth,60,2\nSouth,68,3\n";
const WAVE2: &[u8] = b"school,score,hours\nNorth,95,8\nSouth,58,1\nSouth,99,9\n";

#[tokio::test]
async fn runs_are_reproducible_on_pinned_data_and_change_on_new_data() {
    let Some(py) = python() else {
        eprintln!("RDL_TEST_STATS_PYTHON not set; skipping");
        return;
    };
    let e = env().await;
    let settings = StatsSettings {
        enabled: true,
        python: py,
        timeout_secs: 120,
        ..Default::default()
    };
    upload(&e, "scores.csv", WAVE1, None).await;
    work(&e, &settings).await;

    let params = json!({ "kind": "two_sample", "value": "score", "group": "school" });
    let first = submit(&e, "ttest", params.clone(), json!({}), None).await;
    assert_eq!(first.status, "queued");
    work(&e, &settings).await;
    let first = e.t.db.get_stats_run(&e.scope, first.id).await.unwrap();
    assert_eq!(first.status, "succeeded", "{:?}", first.error_message);
    let result = first.result.clone().unwrap();
    assert_eq!(result["method"], "Welch's two-sample t-test");
    assert_eq!(result["n"], 8);
    assert!(result["p_value"].as_f64().unwrap() > 0.0);
    assert_eq!(first.input_rows, Some(8));
    assert_eq!(first.engine.as_ref().unwrap()["engine_version"], "1");
    let hash = first.output_sha256.clone().unwrap();
    assert_eq!(hash, rdl_stats::output_hash(&result));
    let snaps = first.snapshots.clone().unwrap();
    // The input is kept for the reproducibility bundle.
    let key = rdl_stats::input_key(&e.scope, e.project, first.id).unwrap();
    assert!(!e.storage.get(&key).await.unwrap().is_empty());
    assert!(rdl_stats::reproduction_script(&first).contains(&hash));

    // New data arrives as a new version of the table.
    let table =
        e.t.db
            .list_dataset_tables(&e.scope, e.project)
            .await
            .unwrap()
            .remove(0);
    upload(&e, "scores-wave2.csv", WAVE2, Some(table.id)).await;
    work(&e, &settings).await;

    let pinned = submit(&e, "ttest", params.clone(), snaps.clone(), Some(first.id)).await;
    let latest = submit(&e, "ttest", params.clone(), json!({}), Some(first.id)).await;
    work(&e, &settings).await;
    let pinned = e.t.db.get_stats_run(&e.scope, pinned.id).await.unwrap();
    let latest = e.t.db.get_stats_run(&e.scope, latest.id).await.unwrap();
    assert_eq!(pinned.status, "succeeded");
    assert_eq!(
        pinned.output_sha256.as_deref(),
        Some(hash.as_str()),
        "a pinned rerun reproduces the result exactly"
    );
    assert_eq!(pinned.snapshots, Some(snaps.clone()));
    assert_eq!(pinned.rerun_of, Some(first.id));
    assert_eq!(latest.status, "succeeded");
    assert_eq!(latest.input_rows, Some(11));
    assert_ne!(latest.snapshots, Some(snaps));
    assert_ne!(latest.output_sha256.as_deref(), Some(hash.as_str()));

    // Regression and invalid parameters.
    let reg = submit(
        &e,
        "regression",
        json!({ "outcome": "score", "predictors": ["hours", "school"] }),
        json!({}),
        None,
    )
    .await;
    let bad = submit(
        &e,
        "ttest",
        json!({ "value": "school", "group": "score" }),
        json!({}),
        None,
    )
    .await;
    work(&e, &settings).await;
    let reg = e.t.db.get_stats_run(&e.scope, reg.id).await.unwrap();
    assert_eq!(reg.status, "succeeded", "{:?}", reg.error_message);
    assert_eq!(reg.result.unwrap()["tables"][0]["rows"][1][0], "hours");
    let bad = e.t.db.get_stats_run(&e.scope, bad.id).await.unwrap();
    assert_eq!(
        (bad.status.as_str(), bad.error_code.as_deref()),
        ("failed", Some("invalid_params"))
    );
    assert!(bad.error_message.unwrap().contains("not numeric"));

    // Inputs above the limit are refused, never truncated.
    let small = StatsSettings {
        max_input_rows: 5,
        ..settings.clone()
    };
    let big = submit(&e, "describe", json!({}), json!({}), None).await;
    work(&e, &small).await;
    let big = e.t.db.get_stats_run(&e.scope, big.id).await.unwrap();
    assert_eq!(big.error_code.as_deref(), Some("input_too_large"));
    assert!(big.result.is_none());

    // Another tenant sees nothing.
    let (other, _) = tenant(&e.t, "stats-bob").await;
    assert!(matches!(
        e.t.db.get_stats_run(&other, first.id).await,
        Err(rdl_db::DbError::NotFound)
    ));
}

fn fake_engine(dir: &std::path::Path, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("fake-python");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().into_owned()
}

#[tokio::test]
async fn engine_gets_a_clean_environment_and_a_deadline() {
    let dir = tempfile::tempdir().unwrap();
    // Environment and working directory as the engine sees them.
    let py = fake_engine(
        dir.path(),
        r#"cat >/dev/null; printf '{"ok":true,"result":{"env":"%s","pwd":"%s","files":"%s"},"engine":{}}' "$(env | grep -v '^PWD=' | sort | tr '\n' ' ')" "$PWD" "$(ls -A)""#,
    );
    let s = StatsSettings {
        python: py,
        timeout_secs: 10,
        ..Default::default()
    };
    let EngineOutput::Ok { result, .. } =
        rdl_stats::run_engine(&s, &json!({"analysis": "describe"}))
            .await
            .unwrap()
    else {
        panic!()
    };
    let env = result["env"].as_str().unwrap();
    assert!(
        !env.contains("RDL_TEST_ADMIN_URL") && !env.contains("HOME=") && !env.contains("AWS_"),
        "{env}"
    );
    assert!(
        env.contains("OPENBLAS_NUM_THREADS=1") && env.contains("RDL_STATS_MAX_MEMORY_MB=2048"),
        "{env}"
    );
    assert_eq!(result["files"], "", "the working directory starts empty");
    assert_ne!(
        result["pwd"].as_str().unwrap(),
        std::env::current_dir().unwrap().to_string_lossy()
    );

    // A hung engine is killed at the deadline.
    let slow = StatsSettings {
        python: fake_engine(dir.path(), "sleep 30"),
        timeout_secs: 1,
        ..Default::default()
    };
    let started = std::time::Instant::now();
    assert!(matches!(
        rdl_stats::run_engine(&slow, &json!({})).await,
        Err(EngineError::Timeout)
    ));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));

    // Garbage output is an engine failure, not a result.
    let junk = StatsSettings {
        python: fake_engine(dir.path(), "echo hello"),
        ..Default::default()
    };
    assert!(matches!(
        rdl_stats::run_engine(&junk, &json!({})).await,
        Err(EngineError::Failed(_))
    ));
    let err = StatsSettings {
        python: fake_engine(
            dir.path(),
            r#"printf '{"ok":false,"error":{"code":"invalid_params","message":"m"},"engine":{"v":"1"}}'"#,
        ),
        ..Default::default()
    };
    let EngineOutput::Err {
        code,
        message,
        mut engine,
    } = rdl_stats::run_engine(&err, &json!({})).await.unwrap()
    else {
        panic!("expected an engine error")
    };
    assert_eq!((code.as_str(), message.as_str()), ("invalid_params", "m"));
    // KI-027: how the engine was confined is recorded with the run.
    let sandbox = engine.as_object_mut().unwrap().remove("sandbox").unwrap();
    assert_eq!(engine, json!({"v": "1"}));
    if rdl_stats::sandbox::abi().is_some() {
        assert!(
            sandbox.as_str().unwrap().starts_with("landlock-abi"),
            "{sandbox}"
        );
    }
}
