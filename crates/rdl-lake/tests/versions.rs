//! US-6.7: appending files to a table as new versions, with schema evolution
//! and snapshot-pinned reads.

#![allow(clippy::unwrap_used)]

use bytes::Bytes;
use futures::TryStreamExt;
use rdl_core::{ProjectId, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::testing::{TestDb, test_db};
use rdl_db::{DatasetFile, DbError};
use rdl_jobs::{Processed, Worker, WorkerConfig};
use rdl_lake::query::{QueryLimits, QueryTable};
use rdl_lake::{Lake, LakeSettings, TableIdent};
use rdl_storage::{ObjectKey, Storage, Zone, sanitize_file_name};
use std::sync::Arc;
use uuid::Uuid;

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
    let (scope, project) = tenant(&t, "ver-alice").await;
    let dir = tempfile::tempdir().unwrap();
    let lake = LakeSettings::Memory {
        root: dir.path().join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let storage = Storage::memory();
    let mut worker = Worker::new(t.worker.clone(), WorkerConfig::new("ver-test"));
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
    project: ProjectId,
    name: &str,
    content: &[u8],
    target: Option<Uuid>,
) -> Result<DatasetFile, DbError> {
    let session =
        e.t.db
            .create_upload_session_for(
                &e.scope,
                project,
                name,
                &sanitize_file_name(name),
                content.len() as i64,
                1,
                target,
            )
            .await?;
    let k = ObjectKey::new(
        &e.scope,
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
    Ok(e.t
        .db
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
        .0)
}

async fn drain(e: &Env) -> Vec<(String, Processed)> {
    let mut out = vec![];
    while let Some((job, p)) = e.worker.run_once().await.unwrap() {
        out.push((job.kind, p));
    }
    out
}

async fn rows_at(e: &Env, table_name: &str, snapshot: i64) -> Vec<Vec<serde_json::Value>> {
    let t = QueryTable {
        alias: "v".into(),
        ident: TableIdent::new(
            rdl_lake::namespace_for(e.scope.tenant_id, e.project),
            table_name.into(),
        ),
        snapshot_id: snapshot,
    };
    e.lake
        .query(
            &[t],
            "SELECT * FROM v ORDER BY student",
            QueryLimits::default(),
        )
        .await
        .unwrap()
        .rows
}

#[tokio::test]
async fn appended_files_become_versions_with_schema_evolution() {
    let e = env().await;
    let f1 = upload(
        &e,
        e.project,
        "visits.csv",
        b"student,score\ns1,70\ns2,80\n",
        None,
    )
    .await
    .unwrap();
    drain(&e).await;
    let table = e.t.db.file_table(&e.scope, f1.id).await.unwrap();
    // Wave 2: one new column, one column missing, a row.
    let f2 = upload(
        &e,
        e.project,
        "visits-wave2.csv",
        b"student,site\ns3,North\n",
        Some(table.id),
    )
    .await
    .unwrap();
    assert_eq!(f2.target_table_id, Some(table.id));
    let ran = drain(&e).await;
    assert!(
        ran.iter().all(|(_, p)| matches!(p, Processed::Succeeded)),
        "{ran:?}"
    );
    assert!(
        e.t.db.file_table(&e.scope, f2.id).await.is_err(),
        "an appended file gets no table of its own"
    );

    let versions =
        e.t.db
            .list_table_versions(&e.scope, table.id)
            .await
            .unwrap();
    assert_eq!(
        versions.iter().map(|v| v.version).collect::<Vec<_>>(),
        [2, 1]
    );
    let (v2, v1) = (&versions[0], &versions[1]);
    assert_eq!((v1.rows_added, v1.total_rows), (2, 2));
    assert_eq!((v2.rows_added, v2.total_rows, v2.column_count), (1, 3, 3));
    assert_eq!(v2.added_columns, serde_json::json!(["site"]));
    let now = e.t.db.get_dataset_table(&e.scope, table.id).await.unwrap();
    assert_eq!(
        (now.snapshot_id, now.row_count, now.column_count),
        (v2.snapshot_id, 3, 3)
    );

    // Each version reads back exactly as it was.
    assert_eq!(
        rows_at(&e, &table.table_name, v1.snapshot_id).await,
        vec![
            vec![serde_json::json!("s1"), serde_json::json!("70")],
            vec![serde_json::json!("s2"), serde_json::json!("80")]
        ]
    );
    let latest = rows_at(&e, &table.table_name, v2.snapshot_id).await;
    assert_eq!(latest.len(), 3);
    assert_eq!(
        latest[0],
        vec![
            serde_json::json!("s1"),
            serde_json::json!("70"),
            serde_json::Value::Null
        ],
        "old rows read the new column as NULL"
    );
    assert_eq!(
        latest[2],
        vec![
            serde_json::json!("s3"),
            serde_json::Value::Null,
            serde_json::json!("North")
        ]
    );

    let actions: Vec<String> =
        e.t.db
            .list_audit(&e.scope, 100, None)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.action)
            .collect();
    assert!(actions.contains(&"dataset_table.append".to_string()));
}

#[tokio::test]
async fn a_rerun_does_not_append_twice() {
    let e = env().await;
    let f1 = upload(&e, e.project, "a.csv", b"student,score\ns1,1\n", None)
        .await
        .unwrap();
    drain(&e).await;
    let table = e.t.db.file_table(&e.scope, f1.id).await.unwrap();
    let f2 = upload(
        &e,
        e.project,
        "b.csv",
        b"student,score\ns2,2\n",
        Some(table.id),
    )
    .await
    .unwrap();
    drain(&e).await;
    e.t.db
        .enqueue_job(
            &e.scope,
            rdl_db::NewJob {
                kind: rdl_lake::job::KIND.into(),
                idempotency_key: format!("rerun:{}", f2.id),
                project_id: Some(e.project),
                payload: serde_json::json!({ "dataset_file_id": f2.id }),
                max_attempts: 1,
            },
        )
        .await
        .unwrap();
    drain(&e).await;
    let versions =
        e.t.db
            .list_table_versions(&e.scope, table.id)
            .await
            .unwrap();
    assert_eq!(versions.len(), 2);
    let ident = TableIdent::new(
        rdl_lake::namespace_for(e.scope.tenant_id, e.project),
        table.table_name.clone(),
    );
    let t = e.lake.catalog().load_table(&ident).await.unwrap();
    assert_eq!(t.metadata().snapshots().count(), 2);
    let rows: usize = t
        .scan()
        .select_all()
        .build()
        .unwrap()
        .to_arrow()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap()
        .iter()
        .map(|b| b.num_rows())
        .sum();
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn targets_must_be_tables_of_the_same_project_and_tenant() {
    let e = env().await;
    let f1 = upload(&e, e.project, "a.csv", b"student,score\ns1,1\n", None)
        .await
        .unwrap();
    drain(&e).await;
    let table = e.t.db.file_table(&e.scope, f1.id).await.unwrap();
    // Another project of the same tenant.
    let ws = e.t.db.create_workspace(&e.scope, "Other").await.unwrap();
    let p2 =
        e.t.db
            .create_project(
                &e.scope,
                WorkspaceId(ws.id),
                rdl_db::NewProject {
                    title: "Q".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    assert!(matches!(
        upload(&e, ProjectId(p2.id), "b.csv", b"x\n1\n", Some(table.id)).await,
        Err(DbError::NotFound)
    ));
    // Another tenant.
    let (other, other_project) = tenant(&e.t, "ver-bob").await;
    let s =
        e.t.db
            .create_upload_session_for(
                &other,
                other_project,
                "c.csv",
                "c.csv",
                3,
                1,
                Some(table.id),
            )
            .await;
    assert!(matches!(s, Err(DbError::NotFound)), "{s:?}");
    assert!(
        e.t.db
            .list_table_versions(&other, table.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_incompatible_value_fails_the_append_and_leaves_the_table() {
    let e = env().await;
    let f1 = upload(&e, e.project, "a.csv", b"student,score\ns1,1\n", None)
        .await
        .unwrap();
    drain(&e).await;
    let table = e.t.db.file_table(&e.scope, f1.id).await.unwrap();
    upload(
        &e,
        e.project,
        "b.csv",
        b"student,score\ns2,not-a-number\n",
        Some(table.id),
    )
    .await
    .unwrap();
    let ran = drain(&e).await;
    let lake_runs: Vec<_> = ran.iter().filter(|(k, _)| k == "lake.table").collect();
    assert!(
        matches!(lake_runs.last().unwrap().1, Processed::Failed),
        "{ran:?}"
    );
    assert_eq!(
        e.t.db
            .list_table_versions(&e.scope, table.id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        e.t.db
            .get_dataset_table(&e.scope, table.id)
            .await
            .unwrap()
            .row_count,
        1
    );
}
