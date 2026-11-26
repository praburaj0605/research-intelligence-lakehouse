//! US-6.2: bronze Parquet → silver Iceberg table, on the in-memory catalog
//! over a local directory. `rest.rs` runs the REST/Lakekeeper variants in CI.

#![allow(clippy::unwrap_used)]

use arrow::array::{
    Array, ArrayRef, AsArray, DictionaryArray, Int64Array, LargeStringArray, ListArray, NullArray,
    RecordBatch, TimestampNanosecondArray, UInt64Array,
};
use arrow::datatypes::{DataType, Field, Int32Type, Int64Type, Schema};
use futures::TryStreamExt;
use rdl_core::{ProjectId, Role, TenantId, TenantScope, UserId};
use rdl_lake::{Lake, LakeSettings, namespace_for, table_name_for};
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

fn scope(tenant: TenantId) -> TenantScope {
    TenantScope {
        tenant_id: tenant,
        actor: UserId::new(),
        role: Role::Researcher,
    }
}

async fn lake(dir: &Path) -> Lake {
    LakeSettings::Memory {
        root: dir.join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap()
}

/// A bronze file with types Iceberg v2 doesn't have.
fn write_bronze(path: &Path, rows: usize) {
    let n = rows as i64;
    let ids: ArrayRef = Arc::new(Int64Array::from_iter_values(0..n));
    let names: ArrayRef = Arc::new(LargeStringArray::from_iter((0..n).map(|i| {
        if i % 3 == 0 {
            None
        } else {
            Some(format!("naïve-{i}"))
        }
    })));
    let big: ArrayRef = Arc::new(UInt64Array::from_iter_values(
        (0..n).map(|i| u64::MAX - i as u64),
    ));
    let cat: ArrayRef = Arc::new(
        (0..n)
            .map(|i| ["a", "b", "c"][(i % 3) as usize])
            .collect::<DictionaryArray<Int32Type>>(),
    );
    let ts: ArrayRef = Arc::new(
        TimestampNanosecondArray::from_iter_values((0..n).map(|i| 1_700_000_000_123_456_789 + i))
            .with_timezone("Asia/Kolkata"),
    );
    let list: ArrayRef = Arc::new(ListArray::from_iter_primitive::<Int64Type, _, _>(
        (0..n).map(|i| Some(vec![Some(i), None])),
    ));
    let empty: ArrayRef = Arc::new(NullArray::new(rows));
    let schema = Arc::new(Schema::new(
        [
            ("id", &ids),
            ("name", &names),
            ("big", &big),
            ("cat", &cat),
            ("ts", &ts),
            ("list", &list),
            ("empty", &empty),
        ]
        .iter()
        .map(|(n, a)| Field::new(*n, a.data_type().clone(), true))
        .collect::<Vec<_>>(),
    ));
    let batch =
        RecordBatch::try_new(schema.clone(), vec![ids, names, big, cat, ts, list, empty]).unwrap();
    let mut w =
        parquet::arrow::ArrowWriter::try_new(std::fs::File::create(path).unwrap(), schema, None)
            .unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();
}

async fn read_all(
    lake: &Lake,
    scope: &TenantScope,
    project: ProjectId,
    file: Uuid,
) -> Vec<RecordBatch> {
    let t = lake.load_file_table(scope, project, file).await.unwrap();
    t.scan()
        .select_all()
        .build()
        .unwrap()
        .to_arrow()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

#[tokio::test]
async fn bronze_file_becomes_a_tenant_scoped_iceberg_table() {
    let dir = tempfile::tempdir().unwrap();
    let lake = lake(dir.path()).await;
    let (tenant, project, file) = (TenantId::new(), ProjectId::new(), Uuid::now_v7());
    let s = scope(tenant);
    let bronze = dir.path().join("data.parquet");
    write_bronze(&bronze, 20_000);

    let w = lake
        .write_file_table(&s, project, file, Uuid::now_v7(), &bronze)
        .await
        .unwrap();
    assert!(!w.reused);
    assert_eq!(w.rows, 20_000);
    assert_eq!(w.columns, 7);
    assert_eq!(w.namespace, namespace_for(tenant, project).to_url_string());
    assert_eq!(w.table, table_name_for(file));
    let prefix = format!(
        "/tenants/{}/projects/{}/silver/tables/",
        tenant.as_uuid(),
        project.as_uuid()
    );
    assert!(
        w.location.contains(&prefix),
        "location {} is under the tenant prefix",
        w.location
    );

    // Every data file sits under the table location.
    let t = lake.load_file_table(&s, project, file).await.unwrap();
    let tasks: Vec<_> = t
        .scan()
        .select_all()
        .build()
        .unwrap()
        .plan_files()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(!tasks.is_empty());
    for task in &tasks {
        assert!(
            task.data_file_path().starts_with(&w.location),
            "{}",
            task.data_file_path()
        );
    }

    // Values survive the type mapping.
    let batches = read_all(&lake, &s, project, file).await;
    let rows: usize = batches.iter().map(|b| b.num_rows()).sum();
    assert_eq!(rows, 20_000);
    let b = &batches[0];
    let col = |n: &str| b.column(b.schema().index_of(n).unwrap()).clone();
    assert_eq!(col("big").data_type(), &DataType::Decimal128(20, 0));
    assert_eq!(
        col("big")
            .as_primitive::<arrow::datatypes::Decimal128Type>()
            .value(0),
        u64::MAX as i128
    );
    assert_eq!(col("name").as_string::<i32>().value(1), "naïve-1");
    assert!(col("name").is_null(0));
    assert_eq!(col("cat").as_string::<i32>().value(2), "c");
    let ts = col("ts");
    assert_eq!(
        ts.data_type(),
        &DataType::Timestamp(
            arrow::datatypes::TimeUnit::Microsecond,
            Some("+00:00".into())
        )
    );
    assert_eq!(
        ts.as_primitive::<arrow::datatypes::TimestampMicrosecondType>()
            .value(0),
        1_700_000_000_123_456
    );
    assert_eq!(col("list").as_string::<i32>().value(3), "[3, ]");
    assert!(col("empty").is_null(5));
}

#[tokio::test]
async fn rewriting_the_same_file_reuses_the_committed_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let lake = lake(dir.path()).await;
    let (s, project, file) = (scope(TenantId::new()), ProjectId::new(), Uuid::now_v7());
    let bronze = dir.path().join("data.parquet");
    write_bronze(&bronze, 10);
    let first = lake
        .write_file_table(&s, project, file, Uuid::now_v7(), &bronze)
        .await
        .unwrap();
    let again = lake
        .write_file_table(&s, project, file, Uuid::now_v7(), &bronze)
        .await
        .unwrap();
    assert!(again.reused);
    assert_eq!(again.snapshot_id, first.snapshot_id);
    assert_eq!(again.rows, 10);
    let t = lake.load_file_table(&s, project, file).await.unwrap();
    assert_eq!(t.metadata().snapshots().count(), 1, "no duplicate append");
    let rows: usize = read_all(&lake, &s, project, file)
        .await
        .iter()
        .map(|b| b.num_rows())
        .sum();
    assert_eq!(rows, 10);
}

#[tokio::test]
async fn another_tenant_cannot_reach_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let lake = lake(dir.path()).await;
    let (owner, project, file) = (scope(TenantId::new()), ProjectId::new(), Uuid::now_v7());
    let bronze = dir.path().join("data.parquet");
    write_bronze(&bronze, 5);
    lake.write_file_table(&owner, project, file, Uuid::now_v7(), &bronze)
        .await
        .unwrap();
    // Same project and file ids, different tenant: a different namespace.
    let other = scope(TenantId::new());
    assert!(lake.load_file_table(&other, project, file).await.is_err());
    assert_ne!(
        namespace_for(owner.tenant_id, project),
        namespace_for(other.tenant_id, project)
    );
}

#[tokio::test]
async fn a_file_with_no_rows_becomes_an_empty_table() {
    let dir = tempfile::tempdir().unwrap();
    let lake = lake(dir.path()).await;
    let (s, project, file) = (scope(TenantId::new()), ProjectId::new(), Uuid::now_v7());
    let bronze = dir.path().join("data.parquet");
    write_bronze(&bronze, 0);
    let w = lake
        .write_file_table(&s, project, file, Uuid::now_v7(), &bronze)
        .await
        .unwrap();
    assert_eq!(w.rows, 0);
    assert_eq!(w.columns, 7);
}

#[tokio::test]
async fn a_non_parquet_input_is_a_read_error() {
    let dir = tempfile::tempdir().unwrap();
    let lake = lake(dir.path()).await;
    let bronze = dir.path().join("data.parquet");
    std::fs::write(&bronze, b"not parquet").unwrap();
    let err = lake
        .write_file_table(
            &scope(TenantId::new()),
            ProjectId::new(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            &bronze,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, rdl_lake::LakeError::Read(_)), "{err}");
}
