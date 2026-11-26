//! DG-5: DataFusion query controls over Iceberg tables.
//!
//! Design under test: the query path never registers the Iceberg catalog
//! (`IcebergCatalogProvider` exposes every namespace). Each request gets a fresh
//! `SessionContext` holding only the tables the caller is authorized for, as
//! snapshot-pinned, read-only `IcebergStaticTableProvider`s, plus a bounded
//! memory pool, no spill directory, SQL options that reject DDL/DML/statements,
//! and a deadline.

#![allow(clippy::unwrap_used)]

use datafusion::arrow::array::Int64Array;
use datafusion::catalog::{MemoryCatalogProvider, MemorySchemaProvider};
use datafusion::execution::disk_manager::{DiskManagerBuilder, DiskManagerMode};
use datafusion::execution::memory_pool::{GreedyMemoryPool, MemoryPool};
use datafusion::execution::runtime_env::RuntimeEnvBuilder;
use datafusion::prelude::{SQLOptions, SessionConfig, SessionContext};
use iceberg::spec::{NestedField, PrimitiveType, Schema, Type};
use iceberg::{Catalog, CatalogBuilder, NamespaceIdent, TableCreation, TableIdent};
use iceberg_datafusion::{IcebergCatalogProvider, IcebergStaticTableProvider};
use iceberg_storage_opendal::OpenDalStorageFactory;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HEAVY: &str = "SELECT sum(v) FROM generate_series(1, 5000000000) AS t(v)";

struct Fixture {
    catalog: Arc<dyn Catalog>,
    _dir: tempfile::TempDir,
    a: TableIdent,
    b: TableIdent,
}

/// Two tenants, one `scores` table each, in one shared catalog.
async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let props = HashMap::from([(
        "warehouse".to_string(),
        format!("file://{}", dir.path().display()),
    )]);
    let catalog: Arc<dyn Catalog> = Arc::new(
        iceberg::memory::MemoryCatalogBuilder::default()
            .with_storage_factory(Arc::new(OpenDalStorageFactory::Fs))
            .load("mem", props)
            .await
            .unwrap(),
    );
    let schema = Schema::builder()
        .with_fields(vec![
            NestedField::required(1, "id", Type::Primitive(PrimitiveType::Long)).into(),
            NestedField::optional(2, "secret", Type::Primitive(PrimitiveType::String)).into(),
        ])
        .build()
        .unwrap();
    let mut ids = vec![];
    for tenant in ["a", "b"] {
        let ns = NamespaceIdent::new(format!("t_{tenant}__p_main"));
        catalog.create_namespace(&ns, HashMap::new()).await.unwrap();
        let c = TableCreation::builder()
            .name("scores".into())
            .schema(schema.clone())
            .build();
        catalog.create_table(&ns, c).await.unwrap();
        ids.push(TableIdent::new(ns, "scores".into()));
    }
    // Load data through a privileged writer context (never used for queries).
    let w = SessionContext::new();
    w.register_catalog(
        "lake",
        Arc::new(
            IcebergCatalogProvider::try_new(catalog.clone())
                .await
                .unwrap(),
        ),
    );
    for (t, rows) in [(&ids[0], "(1,'a1'),(2,'a2')"), (&ids[1], "(1,'b-secret')")] {
        let sql = format!(
            "INSERT INTO lake.{}.scores VALUES {rows}",
            t.namespace().to_url_string()
        );
        w.sql(&sql).await.unwrap().collect().await.unwrap();
    }
    let b = ids.pop().unwrap();
    let a = ids.pop().unwrap();
    Fixture {
        catalog,
        _dir: dir,
        a,
        b,
    }
}

/// The per-request query context: only `allowed` tables, as `data.<name>`.
async fn query_ctx(
    f: &Fixture,
    allowed: &[(&str, &TableIdent)],
    pool: Arc<dyn MemoryPool>,
) -> SessionContext {
    let runtime = RuntimeEnvBuilder::new()
        .with_memory_pool(pool)
        .with_disk_manager_builder(
            DiskManagerBuilder::default().with_mode(DiskManagerMode::Disabled),
        )
        .build_arc()
        .unwrap();
    let config = SessionConfig::new()
        .with_default_catalog_and_schema("lake", "data")
        .with_create_default_catalog_and_schema(false)
        .with_information_schema(false)
        .with_target_partitions(2);
    let ctx = SessionContext::new_with_config_rt(config, runtime);
    let schema = Arc::new(MemorySchemaProvider::new());
    for (alias, ident) in allowed {
        let table = f.catalog.load_table(ident).await.unwrap();
        let provider = IcebergStaticTableProvider::try_new_from_table(table)
            .await
            .unwrap();
        datafusion::catalog::SchemaProvider::register_table(
            &*schema,
            alias.to_string(),
            Arc::new(provider),
        )
        .unwrap();
    }
    let cat = Arc::new(MemoryCatalogProvider::new());
    datafusion::catalog::CatalogProvider::register_schema(&*cat, "data", schema).unwrap();
    ctx.register_catalog("lake", cat);
    ctx
}

fn read_only() -> SQLOptions {
    SQLOptions::new()
        .with_allow_ddl(false)
        .with_allow_dml(false)
        .with_allow_statements(false)
}

async fn run(
    ctx: &SessionContext,
    sql: &str,
) -> datafusion::error::Result<Vec<datafusion::arrow::array::RecordBatch>> {
    ctx.sql_with_options(sql, read_only())
        .await?
        .collect()
        .await
}

fn big_pool() -> Arc<dyn MemoryPool> {
    Arc::new(GreedyMemoryPool::new(256 << 20))
}

#[tokio::test]
async fn d01_context_contains_only_the_callers_tables() {
    let f = fixture().await;
    let ctx = query_ctx(&f, &[("scores", &f.a)], big_pool()).await;
    let b = run(&ctx, "SELECT count(*) FROM scores").await.unwrap();
    assert_eq!(
        b[0].column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .value(0),
        2
    );
    // Every way of naming tenant B's table fails: it is not in this context.
    let nb = f.b.namespace().to_url_string();
    for sql in [
        format!("SELECT * FROM lake.{nb}.scores"),
        format!("SELECT * FROM {nb}.scores"),
        format!("SELECT * FROM \"{nb}\".scores"),
        "SELECT * FROM datafusion.public.scores".to_string(),
        "SELECT * FROM information_schema.tables".to_string(),
        "SHOW TABLES".to_string(),
    ] {
        let err = run(&ctx, &sql).await.expect_err(&sql).to_string();
        assert!(!err.contains("b-secret"), "{sql}: {err}");
    }
    assert_eq!(ctx.catalog_names(), vec!["lake".to_string()]);
}

#[tokio::test]
async fn d02_writes_ddl_and_file_access_are_rejected() {
    let f = fixture().await;
    let ctx = query_ctx(&f, &[("scores", &f.a)], big_pool()).await;
    for sql in [
        "INSERT INTO scores VALUES (9, 'x')",
        "DELETE FROM scores",
        "UPDATE scores SET secret = 'x'",
        "CREATE TABLE t AS SELECT 1",
        "DROP TABLE scores",
        "CREATE EXTERNAL TABLE leak STORED AS CSV LOCATION '/etc/passwd'",
        "COPY (SELECT 1) TO '/tmp/dg5-copy-out.csv'",
        "SET datafusion.execution.target_partitions = 64",
        "SELECT * FROM read_csv('/etc/passwd')",
        "SELECT * FROM '/etc/passwd'",
    ] {
        assert!(run(&ctx, sql).await.is_err(), "accepted: {sql}");
    }
    assert!(!std::path::Path::new("/tmp/dg5-copy-out.csv").exists());
    // The provider itself is read-only, even if SQL options were misconfigured.
    let err = ctx.sql("INSERT INTO scores VALUES (9, 'x')").await;
    let err = match err {
        Ok(df) => df.collect().await.map(|_| ()).unwrap_err().to_string(),
        Err(e) => e.to_string(),
    };
    eprintln!("DG5 d02: insert without SQL options -> {err}");
    let after = run(&ctx, "SELECT count(*) FROM scores").await.unwrap();
    assert_eq!(
        after[0]
            .column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .value(0),
        2
    );
}

#[tokio::test]
async fn d03_memory_limit_fails_the_query_cleanly() {
    let f = fixture().await;
    let pool: Arc<dyn MemoryPool> = Arc::new(GreedyMemoryPool::new(4 << 20));
    let ctx = query_ctx(&f, &[("scores", &f.a)], pool.clone()).await;
    let err = run(&ctx, "SELECT v % 10000019 AS k, count(*) FROM generate_series(1, 20000000) AS t(v) GROUP BY k ORDER BY k")
        .await
        .expect_err("query over the memory budget must fail");
    let msg = err.to_string();
    eprintln!("DG5 d03: {}", msg.lines().next().unwrap_or_default());
    assert!(
        msg.contains("Resources exhausted") || msg.contains("ResourcesExhausted"),
        "{msg}"
    );
    // Sibling partitions are spawned tasks; they release on drop, shortly after.
    let mut waited = 0;
    while pool.reserved() != 0 && waited < 50 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        waited += 1;
    }
    eprintln!(
        "DG5 d03: reserved after {}ms = {}",
        waited * 20,
        pool.reserved()
    );
    assert_eq!(pool.reserved(), 0, "reservations released after failure");
    // The same context still answers small queries.
    assert!(run(&ctx, "SELECT count(*) FROM scores").await.is_ok());
}

#[tokio::test]
async fn d04_deadline_stops_a_long_query_and_frees_its_memory() {
    let f = fixture().await;
    let pool = big_pool();
    let ctx = query_ctx(&f, &[("scores", &f.a)], pool.clone()).await;
    let started = Instant::now();
    let r = tokio::time::timeout(Duration::from_millis(300), run(&ctx, HEAVY)).await;
    assert!(r.is_err(), "heavy query should outlive the deadline");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "deadline honoured: {:?}",
        started.elapsed()
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(pool.reserved(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn d05_aborting_the_request_cancels_execution() {
    let f = fixture().await;
    let pool = big_pool();
    let ctx = query_ctx(&f, &[("scores", &f.a)], pool.clone()).await;
    let task = tokio::spawn(async move { run(&ctx, HEAVY).await.map(|_| ()) });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !task.is_finished(),
        "heavy query finished too fast to test cancellation"
    );
    let started = Instant::now();
    task.abort();
    let joined = task.await;
    assert!(joined.unwrap_err().is_cancelled());
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "cancel took {:?}",
        started.elapsed()
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(pool.reserved(), 0);
}

#[tokio::test]
async fn d06_snapshot_pinned_reads_are_consistent_during_writes() {
    let f = fixture().await;
    let ctx = query_ctx(&f, &[("scores", &f.a)], big_pool()).await;
    // A writer commits after the request context was built.
    let w = SessionContext::new();
    w.register_catalog(
        "lake",
        Arc::new(
            IcebergCatalogProvider::try_new(f.catalog.clone())
                .await
                .unwrap(),
        ),
    );
    let sql = format!(
        "INSERT INTO lake.{}.scores VALUES (3,'a3')",
        f.a.namespace().to_url_string()
    );
    w.sql(&sql).await.unwrap().collect().await.unwrap();
    let b = run(&ctx, "SELECT count(*) FROM scores").await.unwrap();
    assert_eq!(
        b[0].column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .value(0),
        2,
        "request sees its snapshot"
    );
    let fresh = query_ctx(&f, &[("scores", &f.a)], big_pool()).await;
    let b = run(&fresh, "SELECT count(*) FROM scores").await.unwrap();
    assert_eq!(
        b[0].column(0)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap()
            .value(0),
        3
    );
}
