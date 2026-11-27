//! End-to-end ingestion: quarantine → validation → Arrow → bronze Parquet →
//! immutable raw + manifest → dataset file ready (US-4.2, 4.3, 4.6, 4.7).

#![allow(clippy::unwrap_used)]

use arrow::array::{Array, Float64Array, Int64Array, RecordBatch, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use bytes::Bytes;
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use rdl_core::{ProjectId, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::testing::{TestDb, test_db};
use rdl_db::{DatasetFile, Job};
use rdl_jobs::{Processed, Worker, WorkerConfig};
use rdl_storage::{ObjectKey, Storage, Zone, sanitize_file_name};
use sha2::{Digest, Sha256};
use std::sync::Arc;

struct Env {
    t: TestDb,
    storage: Storage,
    scope: TenantScope,
    project: ProjectId,
    worker: Worker,
}

async fn env() -> Env {
    env_with(Arc::new(rdl_ingest::scan::DisabledScanner)).await
}

async fn env_with(scanner: Arc<dyn rdl_ingest::scan::Scanner>) -> Env {
    let t = test_db().await;
    let u =
        t.db.upsert_user("alice", Some("alice@example.org"), None)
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
    let storage = Storage::memory();
    let mut worker = Worker::new(t.worker.clone(), WorkerConfig::new("ingest-test"));
    rdl_ingest::register(&mut worker, storage.clone(), scanner);
    Env {
        t,
        storage,
        scope,
        project: ProjectId(p.id),
        worker,
    }
}

/// What the upload API does on `complete`, without HTTP.
async fn upload(e: &Env, name: &str, content: &[u8]) -> (DatasetFile, Job) {
    let session =
        e.t.db
            .create_upload_session(
                &e.scope,
                e.project,
                name,
                &sanitize_file_name(name),
                content.len() as i64,
                1,
            )
            .await
            .unwrap();
    let k = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Quarantine,
        &format!("uploads/{}/{}", session.id, session.file_name),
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
            &session,
            k.as_str(),
            w.size as i64,
            &w.sha256,
            rdl_ingest::KIND,
        )
        .await
        .unwrap()
}

async fn run(e: &Env) -> Processed {
    e.worker.run_once().await.unwrap().unwrap().1
}

async fn bronze_batches(e: &Env, f: &DatasetFile) -> Vec<RecordBatch> {
    let k = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Bronze,
        &format!("files/{}/data.parquet", f.id),
    )
    .unwrap();
    let data = e.storage.get(&k).await.unwrap();
    ParquetRecordBatchReaderBuilder::try_new(data)
        .unwrap()
        .build()
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn col_types(f: &DatasetFile) -> Vec<(String, String)> {
    f.schema
        .as_ref()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().into(),
                c["type"].as_str().unwrap().into(),
            )
        })
        .collect()
}

#[tokio::test]
async fn csv_is_ingested_end_to_end_with_raw_manifest_and_bronze() {
    let e = env().await;
    let csv =
        "\u{feff}student_id,name,score,,score\n1,Ana,91.5,x,1\n2,\"Bo, Jr.\",78,y,2\n3,Cy,,z,3\n";
    let (file, job) = upload(&e, "Grades 2026.csv", csv.as_bytes()).await;
    assert_eq!(run(&e).await, Processed::Succeeded);

    let f = e.t.db.get_dataset_file(&e.scope, file.id).await.unwrap();
    assert_eq!(f.status, "ready");
    assert_eq!(
        (f.format.as_deref(), f.row_count, f.column_count),
        (Some("csv"), Some(3), Some(5))
    );
    assert_eq!(
        col_types(&f),
        vec![
            ("student_id".into(), "Int64".into()),
            ("name".into(), "Utf8".into()),
            ("score".into(), "Float64".into()),
            ("column_4".into(), "Utf8".into()),
            ("score_2".into(), "Int64".into()),
        ],
        "BOM stripped, blank and duplicate names normalised"
    );
    // Bronze Parquet has the data.
    let batches = bronze_batches(&e, &f).await;
    let rows: usize = batches.iter().map(RecordBatch::num_rows).sum();
    assert_eq!(rows, 3);
    let b = &batches[0];
    assert_eq!(
        b.column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .value(1),
        "Bo, Jr."
    );
    let score = b.column(2).as_any().downcast_ref::<Float64Array>().unwrap();
    assert!(score.is_null(2));
    // Raw original is byte-identical and immutable; manifest describes it.
    let rk = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Raw,
        &format!("files/{}/Grades_2026.csv", f.id),
    )
    .unwrap();
    let raw = e.storage.get(&rk).await.unwrap();
    assert_eq!(&raw[..], csv.as_bytes());
    assert!(e.storage.put(&rk, Bytes::from_static(b"x")).await.is_err());
    // KI-018: the quarantine copy is removed once the original is in raw.
    assert!(
        e.storage
            .list(&e.scope, e.project, Zone::Quarantine)
            .await
            .unwrap()
            .is_empty()
    );
    let mk = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Raw,
        &format!("files/{}/manifest.json", f.id),
    )
    .unwrap();
    let m: serde_json::Value = serde_json::from_slice(&e.storage.get(&mk).await.unwrap()).unwrap();
    assert_eq!(m["sha256"], hex::encode(Sha256::digest(csv.as_bytes())));
    assert_eq!(m["rows"], 3);
    assert_eq!(m["original_name"], "Grades 2026.csv");
    assert_eq!(m["ingest_job_id"], job.id.to_string());
    // Job result and audit.
    let j = e.t.db.get_job(&e.scope, job.id).await.unwrap();
    assert_eq!(j.status, "succeeded");
    assert_eq!(j.result.unwrap()["rows"], 3);
    assert!(
        e.t.db
            .list_audit(&e.scope, 50, None)
            .await
            .unwrap()
            .iter()
            .any(|a| a.action == "dataset_file.ingest")
    );
    // Everything lives under this tenant's prefix.
    for z in [Zone::Raw, Zone::Bronze] {
        for o in e.storage.list(&e.scope, e.project, z).await.unwrap() {
            assert!(o.key.starts_with(&format!(
                "tenants/{}/projects/{}/",
                e.scope.tenant_id,
                e.project.as_uuid()
            )));
        }
    }
}

#[tokio::test]
async fn json_ndjson_parquet_and_xlsx_are_supported() {
    let e = env().await;
    let (j1, _) = upload(
        &e,
        "a.json",
        br#"[{"id":1,"city":"Pune","ok":true},{"id":2,"city":"Goa","ok":false}]"#,
    )
    .await;
    let (j2, _) = upload(
        &e,
        "b.ndjson",
        b"{\"id\":1,\"v\":0.5}\n{\"id\":2,\"v\":1.5}\n{\"id\":3}\n",
    )
    .await;

    let schema = Arc::new(Schema::new(vec![
        Field::new("k", DataType::Int64, false),
        Field::new("label", DataType::Utf8, true),
    ]));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(Int64Array::from(vec![10, 20])),
            Arc::new(StringArray::from(vec![Some("a"), None])),
        ],
    )
    .unwrap();
    let mut buf = Vec::new();
    let mut w = ArrowWriter::try_new(&mut buf, schema, None).unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();
    let (j3, _) = upload(&e, "c.parquet", &buf).await;

    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.write_string(0, 0, "region").unwrap();
    ws.write_string(0, 1, "enrolled").unwrap();
    ws.write_string(1, 0, "North").unwrap();
    ws.write_number(1, 1, 120).unwrap();
    ws.write_string(2, 0, "South, East").unwrap();
    ws.write_number(2, 1, 95).unwrap();
    let (j4, _) = upload(&e, "d.xlsx", &wb.save_to_buffer().unwrap()).await;

    for _ in 0..4 {
        assert_eq!(run(&e).await, Processed::Succeeded);
    }
    let get = |f: &DatasetFile| {
        let (db, s, id) = (e.t.db.clone(), e.scope.clone(), f.id);
        async move { db.get_dataset_file(&s, id).await.unwrap() }
    };
    let f1 = get(&j1).await;
    assert_eq!(
        (f1.status.as_str(), f1.format.as_deref(), f1.row_count),
        ("ready", Some("json"), Some(2))
    );
    assert!(col_types(&f1).contains(&("ok".into(), "Boolean".into())));
    let f2 = get(&j2).await;
    assert_eq!(
        (f2.format.as_deref(), f2.row_count, f2.column_count),
        (Some("ndjson"), Some(3), Some(2))
    );
    let f3 = get(&j3).await;
    assert_eq!(
        (f3.format.as_deref(), f3.row_count),
        (Some("parquet"), Some(2))
    );
    let f4 = get(&j4).await;
    assert_eq!(
        (f4.format.as_deref(), f4.row_count),
        (Some("xlsx"), Some(2))
    );
    assert_eq!(
        col_types(&f4),
        vec![
            ("region".into(), "Utf8".into()),
            ("enrolled".into(), "Int64".into())
        ]
    );
    let b = bronze_batches(&e, &f4).await;
    assert_eq!(
        b[0].column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap()
            .value(1),
        "South, East"
    );
}

#[tokio::test]
async fn invalid_files_are_rejected_with_safe_reasons_and_not_promoted() {
    let e = env().await;
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        (
            "report.csv",
            b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj".to_vec(),
            // A PDF is recognised (US-3.3), so a renamed one is a mismatch.
            "does not match its .csv extension",
        ),
        (
            "tool.exe",
            b"MZ\x90\x00\x03\x00".to_vec(),
            "unsupported file type",
        ),
        (
            "data.parquet",
            b"a,b\n1,2\n".to_vec(),
            "does not match its .parquet extension",
        ),
        (
            "ragged.csv",
            b"a,b\n1,2\n3,4,secret-value-5\n".to_vec(),
            "could not parse the CSV file",
        ),
        ("bad.json", b"[{\"a\":1},]".to_vec(), "not valid JSON"),
        ("scalars.json", b"[1,2,3]".to_vec(), "not an object"),
        ("header-only.csv", b"a,b,c\n".to_vec(), "no data rows"),
    ];
    let mut files = vec![];
    for (name, content, _) in &cases {
        files.push(upload(&e, name, content).await);
    }
    for _ in &cases {
        assert_eq!(
            run(&e).await,
            Processed::Succeeded,
            "validation outcomes are job successes"
        );
    }
    for ((file, job), (name, _, expect)) in files.iter().zip(&cases) {
        let f = e.t.db.get_dataset_file(&e.scope, file.id).await.unwrap();
        assert_eq!(f.status, "rejected", "{name}");
        let reason = f.rejection_reason.unwrap();
        assert!(reason.contains(expect), "{name}: {reason}");
        assert!(
            !reason.contains("secret-value"),
            "cell values must not leak: {reason}"
        );
        assert_eq!(
            e.t.db
                .get_job(&e.scope, job.id)
                .await
                .unwrap()
                .result
                .unwrap()["status"],
            "rejected"
        );
    }
    assert!(
        e.storage
            .list(&e.scope, e.project, Zone::Raw)
            .await
            .unwrap()
            .is_empty(),
        "rejected files are not promoted"
    );
    assert_eq!(
        e.storage
            .list(&e.scope, e.project, Zone::Quarantine)
            .await
            .unwrap()
            .len(),
        cases.len(),
        "rejected files stay quarantined for review"
    );
    assert!(
        e.storage
            .list(&e.scope, e.project, Zone::Bronze)
            .await
            .unwrap()
            .is_empty()
    );
    let rejects =
        e.t.db
            .list_audit(&e.scope, 100, None)
            .await
            .unwrap()
            .into_iter()
            .filter(|a| a.action == "dataset_file.reject")
            .count();
    assert_eq!(rejects, cases.len());
}

#[tokio::test]
async fn integrity_failure_is_terminal_and_rerun_is_idempotent() {
    let e = env().await;
    // Record a checksum that does not match the stored bytes.
    let session =
        e.t.db
            .create_upload_session(&e.scope, e.project, "a.csv", "a.csv", 8, 1)
            .await
            .unwrap();
    let k = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Quarantine,
        &format!("uploads/{}/a.csv", session.id),
    )
    .unwrap();
    e.storage
        .put(&k, Bytes::from_static(b"a,b\n1,2\n"))
        .await
        .unwrap();
    let wrong = "0".repeat(64);
    let (bad, bad_job) =
        e.t.db
            .complete_upload(&e.scope, &session, k.as_str(), 8, &wrong, rdl_ingest::KIND)
            .await
            .unwrap();
    assert_eq!(run(&e).await, Processed::Failed);
    let j = e.t.db.get_job(&e.scope, bad_job.id).await.unwrap();
    assert!(j.error.unwrap().contains("integrity"));
    assert_ne!(
        e.t.db
            .get_dataset_file(&e.scope, bad.id)
            .await
            .unwrap()
            .status,
        "ready"
    );

    // A good file ingested twice (e.g. a duplicate job) is not reprocessed.
    let (good, _) = upload(&e, "g.csv", b"x\n1\n2\n").await;
    assert_eq!(run(&e).await, Processed::Succeeded);
    drain(&e).await; // the automatic profile job

    let again =
        e.t.db
            .enqueue_job(
                &e.scope,
                rdl_db::NewJob {
                    kind: rdl_ingest::KIND.into(),
                    idempotency_key: "manual-rerun".into(),
                    project_id: Some(e.project),
                    payload: serde_json::json!({ "dataset_file_id": good.id }),
                    max_attempts: 1,
                },
            )
            .await
            .unwrap()
            .0;
    assert_eq!(run(&e).await, Processed::Succeeded);
    assert_eq!(
        e.t.db
            .get_job(&e.scope, again.id)
            .await
            .unwrap()
            .result
            .unwrap()["status"],
        "ready"
    );
    let _ = sqlx::query("SELECT 1").execute(e.t.admin.pool()).await;
}

/// The EICAR antivirus test string, assembled at run time so that no file in
/// the repository trips an antivirus scanner on a developer machine.
fn eicar() -> Vec<u8> {
    r"*H+H$!ELIF-TSET-SURIVITNA-DRADNATS-RACIE$}7)CC7)^P(45XZP\4[PA@%P!O5X"
        .chars()
        .rev()
        .collect::<String>()
        .into_bytes()
}

/// Minimal clamd stand-in speaking INSTREAM: FOUND if the stream contains
/// the EICAR string, OK otherwise.
async fn fake_clamd() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let mut cmd = [0u8; 10];
                s.read_exact(&mut cmd).await.unwrap();
                assert_eq!(&cmd, b"zINSTREAM\0");
                let mut data = Vec::new();
                loop {
                    let mut len = [0u8; 4];
                    s.read_exact(&mut len).await.unwrap();
                    let n = u32::from_be_bytes(len) as usize;
                    if n == 0 {
                        break;
                    }
                    let mut chunk = vec![0u8; n];
                    s.read_exact(&mut chunk).await.unwrap();
                    data.extend(chunk);
                }
                let e = eicar();
                let infected = data.windows(e.len()).any(|w| w == e.as_slice());
                let reply: &[u8] = if infected {
                    b"stream: Win.Test.EICAR_HDB-1 FOUND\0"
                } else {
                    b"stream: OK\0"
                };
                s.write_all(reply).await.unwrap();
            });
        }
    });
    addr
}

#[tokio::test]
async fn malware_is_rejected_before_promotion_and_clean_files_pass_the_scan() {
    let addr = fake_clamd().await;
    let e = env_with(Arc::new(rdl_ingest::scan::ClamdScanner::new(
        addr,
        std::time::Duration::from_secs(5),
    )))
    .await;
    let mut infected = b"id,note\n1,".to_vec();
    infected.extend(eicar());
    infected.extend(b"\n");
    let (bad, _) = upload(&e, "notes.csv", &infected).await;
    let (good, _) = upload(&e, "ok.csv", b"id,v\n1,2\n").await;
    assert_eq!(run(&e).await, Processed::Succeeded);
    assert_eq!(run(&e).await, Processed::Succeeded);

    let b = e.t.db.get_dataset_file(&e.scope, bad.id).await.unwrap();
    assert_eq!(b.status, "rejected");
    assert_eq!(
        b.rejection_reason.as_deref(),
        Some("malware detected; the file was not stored")
    );
    let g = e.t.db.get_dataset_file(&e.scope, good.id).await.unwrap();
    assert_eq!(g.status, "ready");
    // Only the clean file reached raw/bronze.
    let raw = e
        .storage
        .list(&e.scope, e.project, Zone::Raw)
        .await
        .unwrap();
    assert!(
        raw.iter().all(|o| o.key.contains(&good.id.to_string())),
        "{raw:?}"
    );
    assert!(!raw.is_empty());
    let audit = e.t.db.list_audit(&e.scope, 100, None).await.unwrap();
    let hit = audit
        .iter()
        .find(|a| a.action == "dataset_file.malware")
        .expect("malware audited");
    assert_eq!(hit.metadata["signature"], "Win.Test.EICAR_HDB-1");
    assert_eq!(hit.outcome, "denied");
    let mk = ObjectKey::new(
        &e.scope,
        e.project,
        Zone::Raw,
        &format!("files/{}/manifest.json", good.id),
    )
    .unwrap();
    let m: serde_json::Value = serde_json::from_slice(&e.storage.get(&mk).await.unwrap()).unwrap();
    assert_eq!(m["malware_scan"], "clamd");
}

#[tokio::test]
async fn unreachable_scanner_fails_closed_and_retries() {
    // A port nothing listens on.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    drop(l);
    let e = env_with(Arc::new(rdl_ingest::scan::ClamdScanner::new(
        addr,
        std::time::Duration::from_secs(2),
    )))
    .await;
    let (f, job) = upload(&e, "ok.csv", b"id\n1\n").await;
    assert_eq!(run(&e).await, Processed::Retrying);
    let j = e.t.db.get_job(&e.scope, job.id).await.unwrap();
    assert_eq!(j.status, "queued");
    assert!(j.error.unwrap().contains("malware scan did not complete"));
    assert_ne!(
        e.t.db
            .get_dataset_file(&e.scope, f.id)
            .await
            .unwrap()
            .status,
        "ready"
    );
    assert!(
        e.storage
            .list(&e.scope, e.project, Zone::Raw)
            .await
            .unwrap()
            .is_empty(),
        "nothing promoted unscanned"
    );
    assert!(
        e.storage
            .list(&e.scope, e.project, Zone::Bronze)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn abandoned_uploads_are_expired_across_tenants_and_their_parts_deleted() {
    let e = env().await;
    // A second tenant sharing the same storage.
    let u =
        e.t.db
            .upsert_user("bob", Some("bob@example.org"), None)
            .await
            .unwrap();
    let tb =
        e.t.db
            .create_org_tenant(UserId(u.id), "Bob lab")
            .await
            .unwrap();
    let sb =
        e.t.db
            .resolve_scope(UserId(u.id), TenantId(tb.id))
            .await
            .unwrap()
            .unwrap();
    let wsb = e.t.db.create_workspace(&sb, "Main").await.unwrap();
    let pb = ProjectId(
        e.t.db
            .create_project(
                &sb,
                WorkspaceId(wsb.id),
                rdl_db::NewProject {
                    title: "B".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .id,
    );

    async fn staged(
        e: &Env,
        scope: &TenantScope,
        project: ProjectId,
        parts: i32,
    ) -> (uuid::Uuid, Vec<ObjectKey>) {
        let s =
            e.t.db
                .create_upload_session(scope, project, "x.csv", "x.csv", 10, 1)
                .await
                .unwrap();
        let mut keys = vec![];
        for n in 1..=parts {
            let k = ObjectKey::new(
                scope,
                project,
                Zone::Staging,
                &format!("uploads/{}/part-{n:05}", s.id),
            )
            .unwrap();
            e.storage
                .put(&k, Bytes::from_static(b"part"))
                .await
                .unwrap();
            e.t.db
                .record_upload_part(scope, s.id, n, 4, &"a".repeat(64))
                .await
                .unwrap();
            keys.push(k);
        }
        (s.id, keys)
    }
    let (old_a, old_a_keys) = staged(&e, &e.scope, e.project, 2).await;
    let (fresh_a, fresh_a_keys) = staged(&e, &e.scope, e.project, 1).await;
    let (old_b, old_b_keys) = staged(&e, &sb, pb, 1).await;
    sqlx::query(
        "UPDATE upload_sessions SET expires_at = now() - interval '1 hour' WHERE id = ANY($1)",
    )
    .bind(vec![old_a, old_b])
    .execute(e.t.admin.pool())
    .await
    .unwrap();

    // The API role cannot enumerate other tenants' expired sessions.
    assert!(e.t.db.find_expired_uploads(100).await.unwrap().is_empty());

    let closed = rdl_ingest::maintenance::expire_uploads(&e.t.worker, &e.storage)
        .await
        .unwrap();
    assert_eq!(closed, 2);
    for k in old_a_keys.iter().chain(&old_b_keys) {
        assert!(
            !e.storage.exists(k).await.unwrap(),
            "abandoned part deleted: {k:?}"
        );
    }
    assert!(
        e.storage.exists(&fresh_a_keys[0]).await.unwrap(),
        "unexpired upload untouched"
    );
    assert!(matches!(
        e.t.db.open_upload_session(&e.scope, old_a).await,
        Err(rdl_db::DbError::NotFound)
    ));
    assert!(e.t.db.open_upload_session(&e.scope, fresh_a).await.is_ok());
    // Audited in each owning tenant; a second run has nothing to do.
    for s in [&e.scope, &sb] {
        assert!(
            e.t.db
                .list_audit(s, 50, None)
                .await
                .unwrap()
                .iter()
                .any(|a| a.action == "upload.expire")
        );
    }
    assert_eq!(
        rdl_ingest::maintenance::expire_uploads(&e.t.worker, &e.storage)
            .await
            .unwrap(),
        0
    );
}

/// Run queued jobs until the queue is empty.
async fn drain(e: &Env) {
    while e.worker.run_once().await.unwrap().is_some() {}
}

fn col<'a>(p: &'a rdl_db::DatasetProfile, name: &str) -> &'a serde_json::Value {
    p.columns
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap()
}

#[tokio::test]
async fn ingestion_queues_profiling_with_exact_statistics() {
    let e = env().await;
    let csv = "id,group,score,passed,enrolled\n1,A,10,true,2026-01-05\n2,B,20,false,2026-02-10\n3,A,,true,2026-03-15\n4,A,40,true,\n1,A,10,true,2026-01-05\n";
    let (f, _) = upload(&e, "cohort.csv", csv.as_bytes()).await;
    drain(&e).await;
    let p = e.t.db.latest_profile(&e.scope, f.id).await.unwrap();
    assert_eq!(
        (p.version, p.row_count, p.column_count, p.duplicate_rows),
        (1, 5, 5, 1)
    );

    let id = col(&p, "id");
    assert_eq!(
        (
            id["count"].as_u64(),
            id["distinct"].as_u64(),
            id["kind"].as_str()
        ),
        (Some(5), Some(4), Some("numeric"))
    );
    assert_eq!(id["unique_ratio"], 0.8);

    let score = col(&p, "score");
    assert_eq!(
        (
            score["nulls"].as_u64(),
            score["count"].as_u64(),
            score["distinct"].as_u64()
        ),
        (Some(1), Some(4), Some(3))
    );
    assert_eq!(score["null_fraction"], 0.2);
    let n = &score["numeric"];
    assert_eq!(
        (n["min"].as_f64(), n["max"].as_f64(), n["mean"].as_f64()),
        (Some(10.0), Some(40.0), Some(20.0))
    );
    assert!(
        (n["stddev"].as_f64().unwrap() - 14.142_135_623_730_951).abs() < 1e-9,
        "sample stddev of 10,20,40,10"
    );
    assert_eq!(
        (n["p25"].as_f64(), n["median"].as_f64(), n["p75"].as_f64()),
        (Some(10.0), Some(15.0), Some(25.0))
    );
    assert_eq!(n["quantiles_sampled"], false);

    let group = col(&p, "group");
    assert_eq!(
        group["top_values"],
        serde_json::json!([{"value": "A", "count": 4}, {"value": "B", "count": 1}])
    );
    assert_eq!(group["text"]["max_length"], 1);
    let passed = col(&p, "passed");
    assert_eq!(
        passed["boolean"],
        serde_json::json!({"true_count": 4, "false_count": 1})
    );
    // US-5.3: meanings are stored with the profile.
    assert_eq!(group["semantic"]["role"], "category");
    assert_eq!(passed["semantic"]["role"], "flag");
    let enrolled = col(&p, "enrolled");
    assert_eq!(enrolled["semantic"]["role"], "date");
    assert_eq!(enrolled["kind"], "temporal");
    assert_eq!(enrolled["nulls"], 1);
    assert!(
        enrolled["temporal"]["min"]
            .as_str()
            .unwrap()
            .starts_with("2026-01-05")
    );
    assert!(
        enrolled["temporal"]["max"]
            .as_str()
            .unwrap()
            .starts_with("2026-03-15")
    );
    assert!(
        e.t.db
            .list_audit(&e.scope, 50, None)
            .await
            .unwrap()
            .iter()
            .any(|a| a.action == "dataset_file.profile")
    );
}

#[tokio::test]
async fn identifier_like_columns_never_expose_values() {
    let e = env().await;
    let mut csv = String::from("email,cohort\n");
    for i in 0..30 {
        csv.push_str(&format!(
            "student{i}@school.example,{}\n",
            ["2024", "2025", "2026"][i % 3]
        ));
    }
    let (f, _) = upload(&e, "students.csv", csv.as_bytes()).await;
    drain(&e).await;
    let p = e.t.db.latest_profile(&e.scope, f.id).await.unwrap();
    let email = col(&p, "email");
    assert_eq!(email["likely_identifier"], true);
    assert!(
        email.get("top_values").is_none(),
        "no values for identifier-like columns"
    );
    assert!(
        !p.columns.to_string().contains("@school.example"),
        "no raw identifier values anywhere in the profile"
    );
    assert_eq!(email["semantic"]["role"], "contact");
    let cohort = col(&p, "cohort");
    assert_eq!(cohort["likely_identifier"], false);
    assert_eq!(cohort["top_values"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn large_files_use_bounded_memory_with_flagged_approximations() {
    let e = env().await;
    let mut csv = String::with_capacity(2_000_000);
    csv.push_str("n,bucket\n");
    for i in 0..150_000u64 {
        csv.push_str(&format!("{i},{}\n", i % 7));
    }
    let (f, _) = upload(&e, "big.csv", csv.as_bytes()).await;
    drain(&e).await;
    let p = e.t.db.latest_profile(&e.scope, f.id).await.unwrap();
    assert_eq!(p.row_count, 150_000);
    let n = col(&p, "n");
    assert_eq!(n["distinct_is_lower_bound"], true);
    assert_eq!(n["distinct"], rdl_ingest::profile::DISTINCT_CAP as u64);
    assert_eq!(n["numeric"]["quantiles_sampled"], true);
    assert_eq!(n["numeric"]["mean"], 74_999.5);
    let med = n["numeric"]["median"].as_f64().unwrap();
    assert!(
        (med - 75_000.0).abs() < 3_000.0,
        "sampled median close to the true one: {med}"
    );
    assert_eq!(col(&p, "bucket")["distinct"], 7);
}

#[tokio::test]
async fn profiles_are_versioned_and_tenant_scoped() {
    let e = env().await;
    let (f, _) = upload(&e, "a.csv", b"x\n1\n2\n").await;
    assert!(matches!(
        e.t.db.latest_profile(&e.scope, f.id).await,
        Err(rdl_db::DbError::NotFound)
    ));
    drain(&e).await;
    // A manual re-profile creates version 2; the automatic one is never duplicated.
    e.t.db
        .enqueue_job(
            &e.scope,
            rdl_db::NewJob {
                kind: rdl_ingest::PROFILE_KIND.into(),
                idempotency_key: "reprofile-1".into(),
                project_id: Some(e.project),
                payload: serde_json::json!({ "dataset_file_id": f.id }),
                max_attempts: 1,
            },
        )
        .await
        .unwrap();
    drain(&e).await;
    assert_eq!(
        e.t.db.latest_profile(&e.scope, f.id).await.unwrap().version,
        2
    );
    // Another tenant cannot read it.
    let u = e.t.db.upsert_user("bob", None, None).await.unwrap();
    let tb = e.t.db.create_org_tenant(UserId(u.id), "B").await.unwrap();
    let sb =
        e.t.db
            .resolve_scope(UserId(u.id), TenantId(tb.id))
            .await
            .unwrap()
            .unwrap();
    assert!(matches!(
        e.t.db.latest_profile(&sb, f.id).await,
        Err(rdl_db::DbError::NotFound)
    ));
}
