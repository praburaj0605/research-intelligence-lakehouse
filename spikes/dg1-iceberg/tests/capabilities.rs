//! DG-1 capability matrix for Iceberg-Rust 0.11 (+ iceberg-datafusion 0.11 /
//! DataFusion 54). Each test is one row of the matrix in TECHNICAL_DECISIONS.
//!
//! Backends (env):
//! * catalog: in-memory by default; `DG1_SQL_URL=postgres://…` → SQL catalog on Postgres.
//! * `DG1_REST_URI=http://…/catalog` (+ `DG1_REST_WAREHOUSE`) → Iceberg REST catalog
//!   (Lakekeeper in CI). With `DG1_REST_VENDED=1` the client gets no storage keys
//!   and must use credentials vended by the catalog.
//! * storage: local filesystem by default; `DG1_S3_ENDPOINT` (+ `DG1_S3_BUCKET`,
//!   `DG1_S3_ACCESS_KEY`, `DG1_S3_SECRET_KEY`) → S3 (RustFS in CI).

#![allow(clippy::unwrap_used)]

use datafusion::arrow::array::{Array, AsArray, Int64Array};
use datafusion::arrow::datatypes::Int64Type;
use datafusion::prelude::SessionContext;
use futures::TryStreamExt;
use iceberg::spec::{NestedField, PrimitiveType, Schema, Transform, Type, UnboundPartitionSpec};
use iceberg::transaction::{ApplyTransactionAction, Transaction};
use iceberg::{Catalog, CatalogBuilder, NamespaceIdent, TableCreation, TableIdent};
use iceberg_datafusion::IcebergCatalogProvider;
use iceberg_storage_opendal::OpenDalStorageFactory;
use std::collections::HashMap;
use std::sync::Arc;

struct Lake {
    catalog: Arc<dyn Catalog>,
    _dir: Option<tempfile::TempDir>,
    props: HashMap<String, String>,
    sql: bool,
    rest: bool,
    name: String,
}

async fn lake() -> Lake {
    let (warehouse, dir, factory, mut props) = match std::env::var("DG1_S3_ENDPOINT") {
        Ok(ep) => {
            let bucket = std::env::var("DG1_S3_BUCKET").unwrap_or_else(|_| "rdl-test".into());
            let props = HashMap::from([
                ("s3.endpoint".to_string(), ep),
                (
                    "s3.access-key-id".to_string(),
                    std::env::var("DG1_S3_ACCESS_KEY").unwrap(),
                ),
                (
                    "s3.secret-access-key".to_string(),
                    std::env::var("DG1_S3_SECRET_KEY").unwrap(),
                ),
                ("s3.region".to_string(), "us-east-1".to_string()),
                ("s3.path-style-access".to_string(), "true".to_string()),
            ]);
            let wh = format!("s3://{bucket}/dg1/{}", uuid::Uuid::now_v7().simple());
            (
                wh,
                None,
                OpenDalStorageFactory::S3 {
                    customized_credential_load: None,
                },
                props,
            )
        }
        Err(_) => {
            let d = tempfile::tempdir().unwrap();
            let wh = format!("file://{}", d.path().display());
            (wh, Some(d), OpenDalStorageFactory::Fs, HashMap::new())
        }
    };
    props.insert("warehouse".into(), warehouse);
    if let Ok(uri) = std::env::var("DG1_REST_URI") {
        let mut rp = HashMap::from([
            ("uri".to_string(), uri),
            (
                "warehouse".to_string(),
                std::env::var("DG1_REST_WAREHOUSE").unwrap_or_else(|_| "dg1".into()),
            ),
        ]);
        if std::env::var("DG1_REST_VENDED").is_ok() {
            rp.insert(
                "header.X-Iceberg-Access-Delegation".into(),
                "vended-credentials".into(),
            );
        } else {
            rp.extend(props.into_iter().filter(|(k, _)| k.starts_with("s3.")));
        }
        let c = rest_catalog(&rp).await;
        return Lake {
            catalog: Arc::new(c),
            _dir: dir,
            props: rp,
            sql: false,
            rest: true,
            name: String::new(),
        };
    }
    let name = format!("c{}", uuid::Uuid::now_v7().simple());
    let (catalog, sql): (Arc<dyn Catalog>, bool) = match std::env::var("DG1_SQL_URL") {
        Ok(url) => {
            props.insert("uri".into(), url);
            props.insert(
                "sql.bind-style".into(),
                iceberg_catalog_sql::SqlBindStyle::DollarNumeric.to_string(),
            );
            let c = iceberg_catalog_sql::SqlCatalogBuilder::default()
                .with_storage_factory(Arc::new(factory))
                .load(name.clone(), props.clone())
                .await
                .unwrap();
            (Arc::new(c), true)
        }
        Err(_) => {
            let c = iceberg::memory::MemoryCatalogBuilder::default()
                .with_storage_factory(Arc::new(factory))
                .load("mem", props.clone())
                .await
                .unwrap();
            (Arc::new(c), false)
        }
    };
    Lake {
        catalog,
        _dir: dir,
        props,
        sql,
        rest: false,
        name,
    }
}

async fn rest_catalog(props: &HashMap<String, String>) -> iceberg_catalog_rest::RestCatalog {
    iceberg_catalog_rest::RestCatalogBuilder::default()
        .with_storage_factory(Arc::new(OpenDalStorageFactory::S3 {
            customized_credential_load: None,
        }))
        .load("rest", props.clone())
        .await
        .unwrap()
}

fn schema() -> Schema {
    Schema::builder()
        .with_fields(vec![
            NestedField::required(1, "id", Type::Primitive(PrimitiveType::Long)).into(),
            NestedField::optional(2, "score", Type::Primitive(PrimitiveType::Double)).into(),
            NestedField::optional(3, "label", Type::Primitive(PrimitiveType::String)).into(),
        ])
        .build()
        .unwrap()
}

/// One namespace per tenant+project, flattened (portable across catalogs).
fn ns(tag: &str) -> NamespaceIdent {
    NamespaceIdent::new(format!("t_{}__p_{tag}", uuid::Uuid::now_v7().simple()))
}

async fn table(
    l: &Lake,
    ns: &NamespaceIdent,
    name: &str,
    partition: Option<UnboundPartitionSpec>,
) -> TableIdent {
    if !l.catalog.namespace_exists(ns).await.unwrap() {
        l.catalog
            .create_namespace(ns, HashMap::new())
            .await
            .unwrap();
    }
    let mut c = TableCreation::builder()
        .name(name.to_string())
        .schema(schema())
        .build();
    c.partition_spec = partition;
    l.catalog.create_table(ns, c).await.unwrap();
    TableIdent::new(ns.clone(), name.to_string())
}

async fn ctx(l: &Lake) -> SessionContext {
    let ctx = SessionContext::new();
    ctx.register_catalog(
        "lake",
        Arc::new(
            IcebergCatalogProvider::try_new(l.catalog.clone())
                .await
                .unwrap(),
        ),
    );
    ctx
}

async fn scalar(ctx: &SessionContext, sql: &str) -> i64 {
    let b = ctx.sql(sql).await.unwrap().collect().await.unwrap();
    let a = b[0].column(0);
    a.as_any()
        .downcast_ref::<Int64Array>()
        .map(|x| x.value(0))
        .unwrap_or_else(|| {
            datafusion::arrow::compute::cast(a, &datafusion::arrow::datatypes::DataType::Int64)
                .unwrap()
                .as_primitive::<Int64Type>()
                .value(0)
        })
}

fn q(t: &TableIdent) -> String {
    format!("lake.{}.{}", t.namespace().to_url_string(), t.name())
}

async fn rows_at_with(c: &dyn Catalog, t: &TableIdent) -> usize {
    let tbl = c.load_table(t).await.unwrap();
    let batches: Vec<_> = tbl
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
    batches.iter().map(|b| b.num_rows()).sum()
}

async fn rows_at(l: &Lake, t: &TableIdent, snapshot: Option<i64>) -> usize {
    let tbl = l.catalog.load_table(t).await.unwrap();
    let mut b = tbl.scan().select_all();
    if let Some(s) = snapshot {
        b = b.snapshot_id(s);
    }
    let batches: Vec<_> = b
        .build()
        .unwrap()
        .to_arrow()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    batches.iter().map(|b| b.num_rows()).sum()
}

#[tokio::test]
async fn c01_namespaces_and_table_creation() {
    let l = lake().await;
    let n = ns("a");
    let t = table(&l, &n, "scores", None).await;
    assert!(l.catalog.table_exists(&t).await.unwrap());
    assert_eq!(l.catalog.list_tables(&n).await.unwrap(), vec![t.clone()]);
    // Another tenant's namespace is separate.
    let other = ns("b");
    l.catalog
        .create_namespace(&other, HashMap::new())
        .await
        .unwrap();
    assert!(l.catalog.list_tables(&other).await.unwrap().is_empty());
}

#[tokio::test]
async fn c02_append_via_datafusion_insert_and_read_back() {
    let l = lake().await;
    let t = table(&l, &ns("a"), "scores", None).await;
    let c = ctx(&l).await;
    c.sql(&format!(
        "INSERT INTO {} VALUES (1, 9.5, 'a'), (2, 7.0, 'b'), (3, NULL, 'a')",
        q(&t)
    ))
    .await
    .unwrap()
    .collect()
    .await
    .unwrap();
    let c = ctx(&l).await;
    assert_eq!(
        scalar(&c, &format!("SELECT count(*) FROM {}", q(&t))).await,
        3
    );
    assert_eq!(
        scalar(
            &c,
            &format!(
                "SELECT count(*) FROM {} WHERE label = 'a' AND score IS NULL",
                q(&t)
            )
        )
        .await,
        1
    );
    assert_eq!(rows_at(&l, &t, None).await, 3);
}

#[tokio::test]
async fn c03_snapshots_and_time_travel() {
    let l = lake().await;
    let t = table(&l, &ns("a"), "scores", None).await;
    ctx(&l)
        .await
        .sql(&format!(
            "INSERT INTO {} VALUES (1, 1.0, 'x'), (2, 2.0, 'y')",
            q(&t)
        ))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    let s1 = l
        .catalog
        .load_table(&t)
        .await
        .unwrap()
        .metadata()
        .current_snapshot()
        .unwrap()
        .snapshot_id();
    ctx(&l)
        .await
        .sql(&format!("INSERT INTO {} VALUES (3, 3.0, 'z')", q(&t)))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    let tbl = l.catalog.load_table(&t).await.unwrap();
    assert_eq!(tbl.metadata().snapshots().count(), 2);
    assert_eq!(
        rows_at(&l, &t, Some(s1)).await,
        2,
        "time travel to snapshot 1"
    );
    assert_eq!(rows_at(&l, &t, None).await, 3);
    // Time travel through DataFusion via a snapshot-pinned provider.
    let p = iceberg_datafusion::IcebergStaticTableProvider::try_new_from_table_snapshot(tbl, s1)
        .await
        .unwrap();
    let c = SessionContext::new();
    c.register_table("pinned", Arc::new(p)).unwrap();
    assert_eq!(scalar(&c, "SELECT count(*) FROM pinned").await, 2);
}

#[tokio::test]
async fn c04_schema_evolution_add_column() {
    let l = lake().await;
    let t = table(&l, &ns("a"), "scores", None).await;
    ctx(&l)
        .await
        .sql(&format!("INSERT INTO {} VALUES (1, 1.0, 'x')", q(&t)))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    let tbl = l.catalog.load_table(&t).await.unwrap();
    let tx = Transaction::new(&tbl);
    let tx = tx
        .update_schema()
        .add_column(iceberg::transaction::AddColumn::optional(
            "cohort",
            Type::Primitive(PrimitiveType::String),
        ))
        .apply(tx)
        .unwrap();
    tx.commit(&*l.catalog).await.unwrap();
    let c = ctx(&l).await;
    c.sql(&format!(
        "INSERT INTO {} VALUES (2, 2.0, 'y', '2026')",
        q(&t)
    ))
    .await
    .unwrap()
    .collect()
    .await
    .unwrap();
    let c = ctx(&l).await;
    assert_eq!(
        scalar(
            &c,
            &format!("SELECT count(*) FROM {} WHERE cohort IS NULL", q(&t))
        )
        .await,
        1,
        "old rows read as NULL"
    );
    assert_eq!(
        scalar(
            &c,
            &format!("SELECT count(*) FROM {} WHERE cohort = '2026'", q(&t))
        )
        .await,
        1
    );
}

#[tokio::test]
async fn c05_partitioned_table_write_and_prune() {
    let l = lake().await;
    let spec = UnboundPartitionSpec::builder()
        .add_partition_field(3, "label", Transform::Identity)
        .unwrap()
        .build();
    let t = table(&l, &ns("a"), "parted", Some(spec)).await;
    ctx(&l)
        .await
        .sql(&format!(
            "INSERT INTO {} VALUES (1, 1.0, 'a'), (2, 2.0, 'b'), (3, 3.0, 'a')",
            q(&t)
        ))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    let c = ctx(&l).await;
    assert_eq!(
        scalar(
            &c,
            &format!("SELECT count(*) FROM {} WHERE label = 'a'", q(&t))
        )
        .await,
        2
    );
    // One data file per partition value.
    let tbl = l.catalog.load_table(&t).await.unwrap();
    let tasks: Vec<_> = tbl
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
    assert!(
        tasks.len() >= 2,
        "partitioned write produced {} files",
        tasks.len()
    );
    let pruned: Vec<_> = tbl
        .scan()
        .select_all()
        .with_filter(
            iceberg::expr::Reference::new("label").equal_to(iceberg::spec::Datum::string("b")),
        )
        .build()
        .unwrap()
        .plan_files()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(pruned.len(), 1, "partition pruning");
}

#[tokio::test]
async fn c06_expire_snapshots() {
    let l = lake().await;
    let t = table(&l, &ns("a"), "scores", None).await;
    for i in 0..3 {
        ctx(&l)
            .await
            .sql(&format!("INSERT INTO {} VALUES ({i}, 1.0, 'x')", q(&t)))
            .await
            .unwrap()
            .collect()
            .await
            .unwrap();
    }
    let tbl = l.catalog.load_table(&t).await.unwrap();
    assert_eq!(tbl.metadata().snapshots().count(), 3);
    let tx = Transaction::new(&tbl);
    let tx = tx
        .expire_snapshots()
        .retain_last(1)
        .expire_older_than_ms(i64::MAX)
        .apply(tx)
        .unwrap();
    tx.commit(&*l.catalog).await.unwrap();
    let tbl = l.catalog.load_table(&t).await.unwrap();
    assert_eq!(tbl.metadata().snapshots().count(), 1);
    assert_eq!(rows_at(&l, &t, None).await, 3, "current data intact");
}

#[tokio::test]
async fn c07_concurrent_appends_both_land() {
    let l = lake().await;
    let t = table(&l, &ns("a"), "scores", None).await;
    let (a, b) = (ctx(&l).await, ctx(&l).await);
    let qa = format!("INSERT INTO {} VALUES (1, 1.0, 'a')", q(&t));
    let qb = format!("INSERT INTO {} VALUES (2, 2.0, 'b')", q(&t));
    let (ra, rb) = tokio::join!(async { a.sql(&qa).await.unwrap().collect().await }, async {
        b.sql(&qb).await.unwrap().collect().await
    });
    // Record the behaviour: either both succeed (rebase on retry) or one fails cleanly.
    let ok = [ra.is_ok(), rb.is_ok()];
    let rows = rows_at(&l, &t, None).await;
    eprintln!("DG1 c07: results={ok:?} rows={rows}");
    assert_eq!(
        rows,
        ok.iter().filter(|x| **x).count(),
        "no lost or duplicated rows"
    );
    assert!(ok.iter().any(|x| *x));
}

#[tokio::test]
async fn c08_catalog_persistence_across_restarts() {
    let l = lake().await;
    if !l.sql && !l.rest {
        eprintln!("DG1 c08: skipped (in-memory catalog); runs with DG1_SQL_URL or DG1_REST_URI");
        return;
    }
    let t = table(&l, &ns("a"), "scores", None).await;
    ctx(&l)
        .await
        .sql(&format!("INSERT INTO {} VALUES (1, 1.0, 'a')", q(&t)))
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    // A brand-new catalog instance over the same database sees the table.
    if l.rest {
        let fresh = rest_catalog(&l.props).await;
        let tbl = fresh.load_table(&t).await.unwrap();
        assert_eq!(tbl.metadata().snapshots().count(), 1);
        assert_eq!(
            rows_at_with(&fresh, &t).await,
            1,
            "data readable through a fresh client"
        );
        return;
    }
    let fresh = iceberg_catalog_sql::SqlCatalogBuilder::default()
        .with_storage_factory(Arc::new(if l.props.contains_key("s3.endpoint") {
            OpenDalStorageFactory::S3 {
                customized_credential_load: None,
            }
        } else {
            OpenDalStorageFactory::Fs
        }))
        .load(l.name.clone(), l.props.clone())
        .await;
    let fresh = fresh.unwrap();
    let tbl = fresh.load_table(&t).await.unwrap();
    assert_eq!(tbl.metadata().snapshots().count(), 1);
    let _ = tbl.metadata().current_snapshot().unwrap();
    let _: &dyn Array = &Int64Array::from(vec![1]);
}

#[tokio::test]
async fn c09_stale_base_commit_never_loses_a_concurrent_change() {
    let l = lake().await;
    let t = table(&l, &ns("a"), "scores", None).await;
    // Two writers load the same version, then each evolves the schema.
    let stale_a = l.catalog.load_table(&t).await.unwrap();
    let stale_b = l.catalog.load_table(&t).await.unwrap();
    let add = |tbl: &iceberg::table::Table, col: &str| {
        let tx = Transaction::new(tbl);
        tx.update_schema()
            .add_column(iceberg::transaction::AddColumn::optional(
                col,
                Type::Primitive(PrimitiveType::Int),
            ))
            .apply(tx)
            .unwrap()
    };
    add(&stale_a, "col_a").commit(&*l.catalog).await.unwrap();
    let second = add(&stale_b, "col_b").commit(&*l.catalog).await;
    let fields: Vec<String> = l
        .catalog
        .load_table(&t)
        .await
        .unwrap()
        .metadata()
        .current_schema()
        .as_struct()
        .fields()
        .iter()
        .map(|f| f.name.clone())
        .collect();
    eprintln!(
        "DG1 c09: second commit ok={} fields={fields:?}",
        second.is_ok()
    );
    assert!(
        fields.contains(&"col_a".to_string()),
        "first writer's change was lost"
    );
    if second.is_ok() {
        assert!(fields.contains(&"col_b".to_string()));
    }
}
