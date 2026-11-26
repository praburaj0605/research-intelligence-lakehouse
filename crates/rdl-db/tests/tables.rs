//! US-6.2: the silver table registry is tenant-isolated and audited.

#![allow(clippy::unwrap_used)]

use rdl_core::{ProjectId, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::testing::test_db;
use rdl_db::{Db, DbError, IngestResult, NewDatasetTable, NewProject};
use uuid::Uuid;

async fn tenant(db: &Db, subject: &str) -> (TenantScope, ProjectId) {
    let u = db
        .upsert_user(subject, Some(&format!("{subject}@example.org")), None)
        .await
        .unwrap();
    let t = db
        .create_org_tenant(UserId(u.id), &format!("{subject} lab"))
        .await
        .unwrap();
    let scope = db
        .resolve_scope(UserId(u.id), TenantId(t.id))
        .await
        .unwrap()
        .unwrap();
    let ws = db.create_workspace(&scope, "Main").await.unwrap();
    let p = db
        .create_project(
            &scope,
            WorkspaceId(ws.id),
            NewProject {
                title: "Study".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    (scope, ProjectId(p.id))
}

async fn ready_file(db: &Db, scope: &TenantScope, project: ProjectId) -> Uuid {
    let s = db
        .create_upload_session(scope, project, "a.csv", "a.csv", 3, 1)
        .await
        .unwrap();
    let (f, _) = db
        .complete_upload(scope, &s, "k", 3, &"0".repeat(64), "noop.kind")
        .await
        .unwrap();
    db.mark_file_ready(
        scope,
        f.id,
        &IngestResult {
            format: "csv".into(),
            raw_key: "r".into(),
            bronze_key: "b".into(),
            row_count: 1,
            column_count: 1,
            schema: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    f.id
}

fn table(file_id: Uuid, snapshot_id: i64, schema: &serde_json::Value) -> NewDatasetTable<'_> {
    NewDatasetTable {
        file_id,
        namespace: "ns",
        table_name: "ds",
        location: "s3://b/tenants/x",
        snapshot_id,
        rows: 10,
        cols: 2,
        schema,
        job_id: None,
    }
}

#[tokio::test]
async fn table_registry_is_isolated_upserted_and_audited() {
    let t = test_db().await;
    let (a, pa) = tenant(&t.db, "tbl-a").await;
    let (b, pb) = tenant(&t.db, "tbl-b").await;
    let fa = ready_file(&t.db, &a, pa).await;
    let schema = serde_json::json!({"type": "struct", "fields": []});

    let saved =
        t.db.save_dataset_table(&a, &table(fa, 7, &schema))
            .await
            .unwrap();
    assert_eq!(
        saved.project_id,
        pa.as_uuid(),
        "project comes from the file row"
    );
    let again =
        t.db.save_dataset_table(&a, &table(fa, 9, &schema))
            .await
            .unwrap();
    assert_eq!(again.id, saved.id, "one row per file");
    assert_eq!(again.snapshot_id, 9);
    assert_eq!(t.db.list_dataset_tables(&a, pa).await.unwrap().len(), 1);
    assert_eq!(t.db.file_table(&a, fa).await.unwrap().id, saved.id);

    // Tenant B sees nothing and cannot attach a table to A's file.
    assert!(t.db.list_dataset_tables(&b, pa).await.unwrap().is_empty());
    assert!(matches!(
        t.db.file_table(&b, fa).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        t.db.save_dataset_table(&b, &table(fa, 1, &schema)).await,
        Err(DbError::NotFound)
    ));
    assert!(t.db.list_dataset_tables(&b, pb).await.unwrap().is_empty());

    let actions: Vec<String> =
        t.db.list_audit(&a, 50, None)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.action)
            .collect();
    assert!(
        actions.contains(&"dataset_table.create".to_string()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&"dataset_table.update".to_string()),
        "{actions:?}"
    );
}

#[tokio::test]
async fn a_file_that_is_not_ready_gets_no_table() {
    let t = test_db().await;
    let (a, pa) = tenant(&t.db, "tbl-c").await;
    let s =
        t.db.create_upload_session(&a, pa, "b.csv", "b.csv", 3, 1)
            .await
            .unwrap();
    let (f, _) =
        t.db.complete_upload(&a, &s, "k", 3, &"0".repeat(64), "noop.kind")
            .await
            .unwrap();
    let schema = serde_json::json!({});
    assert!(matches!(
        t.db.save_dataset_table(&a, &table(f.id, 1, &schema)).await,
        Err(DbError::NotFound)
    ));
}
