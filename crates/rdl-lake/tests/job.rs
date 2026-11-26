//! US-6.2 end to end: upload → ingest → `lake.table` → registry row and a
//! readable Iceberg table in the uploader's tenant.

#![allow(clippy::unwrap_used)]

use bytes::Bytes;
use futures::TryStreamExt;
use rdl_core::{ProjectId, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::DatasetFile;
use rdl_db::testing::{TestDb, test_db};
use rdl_jobs::{Processed, Worker, WorkerConfig};
use rdl_lake::{Lake, LakeSettings};
use rdl_storage::{ObjectKey, Storage, Zone, sanitize_file_name};
use std::sync::Arc;

struct Env {
    t: TestDb,
    storage: Storage,
    lake: Lake,
    scope: TenantScope,
    project: ProjectId,
    worker: Worker,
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
    let (scope, project) = tenant(&t, "lake-alice").await;
    let dir = tempfile::tempdir().unwrap();
    let lake = LakeSettings::Memory {
        root: dir.path().join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let storage = Storage::memory();
    let mut worker = Worker::new(t.worker.clone(), WorkerConfig::new("lake-test"));
    rdl_ingest::register_with(
        &mut worker,
        storage.clone(),
        Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_lake::job::register(&mut worker, storage.clone(), lake.clone());
    Env {
        t,
        storage,
        lake,
        scope,
        project,
        worker,
        _dir: dir,
    }
}

async fn upload(
    e: &Env,
    scope: &TenantScope,
    project: ProjectId,
    name: &str,
    content: &[u8],
) -> DatasetFile {
    let session =
        e.t.db
            .create_upload_session(
                scope,
                project,
                name,
                &sanitize_file_name(name),
                content.len() as i64,
                1,
            )
            .await
            .unwrap();
    let k = ObjectKey::new(
        scope,
        project,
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
            scope,
            &session,
            k.as_str(),
            w.size as i64,
            &w.sha256,
            rdl_ingest::KIND,
        )
        .await
        .unwrap()
        .0
}

/// Run jobs until the queue is empty; return (kind, outcome) pairs.
async fn drain(e: &Env) -> Vec<(String, Processed)> {
    let mut out = vec![];
    while let Some((job, p)) = e.worker.run_once().await.unwrap() {
        out.push((job.kind, p));
    }
    out
}

const CSV: &[u8] = b"subject,age,score,site\ns1,34,7.5,Chennai\ns2,41,,Pune\ns3,29,9.25,\n";

#[test]
fn ingest_and_lake_agree_on_the_job_kind() {
    assert_eq!(rdl_ingest::TABLE_KIND, rdl_lake::job::KIND);
}

#[tokio::test]
async fn an_ingested_file_becomes_a_registered_iceberg_table() {
    let e = env().await;
    let f = upload(&e, &e.scope, e.project, "visits.csv", CSV).await;
    let ran = drain(&e).await;
    let kinds: Vec<&str> = ran.iter().map(|(k, _)| k.as_str()).collect();
    assert!(
        kinds.contains(&"ingest.file")
            && kinds.contains(&"profile.file")
            && kinds.contains(&"lake.table"),
        "{kinds:?}"
    );
    for (k, p) in &ran {
        assert!(matches!(p, Processed::Succeeded), "{k}: {p:?}");
    }

    let t = e.t.db.file_table(&e.scope, f.id).await.unwrap();
    assert_eq!(t.row_count, 3);
    assert_eq!(t.column_count, 4);
    assert_eq!(t.project_id, e.project.as_uuid());
    assert!(t.location.contains(&format!(
        "/tenants/{}/projects/{}/silver/tables/",
        e.scope.tenant_id.as_uuid(),
        e.project.as_uuid()
    )));
    assert_eq!(
        e.t.db
            .list_dataset_tables(&e.scope, e.project)
            .await
            .unwrap()
            .len(),
        1
    );

    let table = e
        .lake
        .load_file_table(&e.scope, e.project, f.id)
        .await
        .unwrap();
    assert_eq!(
        table.metadata().current_snapshot().unwrap().snapshot_id(),
        t.snapshot_id
    );
    let batches: Vec<_> = table
        .scan()
        .select_all()
        .build()
        .unwrap()
        .to_arrow()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(batches.iter().map(|b| b.num_rows()).sum::<usize>(), 3);
    let names: Vec<String> = batches[0]
        .schema()
        .fields()
        .iter()
        .map(|f| f.name().clone())
        .collect();
    assert_eq!(names, ["subject", "age", "score", "site"]);
}

#[tokio::test]
async fn rerunning_the_table_job_does_not_append_twice() {
    let e = env().await;
    let f = upload(&e, &e.scope, e.project, "visits.csv", CSV).await;
    drain(&e).await;
    let first = e.t.db.file_table(&e.scope, f.id).await.unwrap();
    // A manual re-run (new idempotency key) of the same file.
    e.t.db
        .enqueue_job(
            &e.scope,
            rdl_db::NewJob {
                kind: rdl_lake::job::KIND.into(),
                idempotency_key: format!("table-rerun:{}", f.id),
                project_id: Some(e.project),
                payload: serde_json::json!({ "dataset_file_id": f.id }),
                max_attempts: 1,
            },
        )
        .await
        .unwrap();
    let ran = drain(&e).await;
    assert!(matches!(ran[..], [(_, Processed::Succeeded)]), "{ran:?}");
    let again = e.t.db.file_table(&e.scope, f.id).await.unwrap();
    assert_eq!(again.snapshot_id, first.snapshot_id);
    let table = e
        .lake
        .load_file_table(&e.scope, e.project, f.id)
        .await
        .unwrap();
    assert_eq!(table.metadata().snapshots().count(), 1);
}

#[tokio::test]
async fn tables_follow_the_uploaders_tenant() {
    let e = env().await;
    let (other, other_project) = tenant(&e.t, "lake-bob").await;
    let fa = upload(&e, &e.scope, e.project, "a.csv", CSV).await;
    let fb = upload(&e, &other, other_project, "b.csv", CSV).await;
    drain(&e).await;
    assert!(e.t.db.file_table(&e.scope, fa.id).await.is_ok());
    assert!(
        e.t.db.file_table(&e.scope, fb.id).await.is_err(),
        "A sees B's table"
    );
    assert!(e.t.db.file_table(&other, fb.id).await.is_ok());
    assert!(
        e.lake
            .load_file_table(&e.scope, other_project, fb.id)
            .await
            .is_err(),
        "A's scope opens B's table"
    );
    assert!(
        e.lake
            .load_file_table(&other, other_project, fb.id)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_rejected_upload_gets_no_table_job() {
    let e = env().await;
    upload(&e, &e.scope, e.project, "notes.csv", b"\x00\x01\x02binary").await;
    let ran = drain(&e).await;
    assert!(ran.iter().all(|(k, _)| k != "lake.table"), "{ran:?}");
}
