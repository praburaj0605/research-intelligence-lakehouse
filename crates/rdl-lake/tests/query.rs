//! US-6.3: read-only SQL over exactly the caller's tables (TD-020).

#![allow(clippy::unwrap_used)]

use arrow::array::{ArrayRef, Float64Array, Int64Array, RecordBatch, StringArray};
use arrow::datatypes::{Field, Schema};
use iceberg::TableIdent;
use rdl_core::{ProjectId, Role, TenantId, TenantScope, UserId};
use rdl_lake::query::{QueryError, QueryLimits, QueryTable, check_sql};
use rdl_lake::{Lake, LakeSettings, namespace_for, table_name_for};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

struct Fx {
    lake: Lake,
    a: QueryTable,
    b: QueryTable,
    _dir: tempfile::TempDir,
}

fn scope() -> TenantScope {
    TenantScope {
        tenant_id: TenantId::new(),
        actor: UserId::new(),
        role: Role::Researcher,
    }
}

fn bronze(path: &std::path::Path, n: i64, label: &str) {
    let ids: ArrayRef = Arc::new(Int64Array::from_iter_values(
        (0..n).map(|i| i + 9_007_199_254_740_990),
    ));
    let score: ArrayRef = Arc::new(Float64Array::from_iter(
        (0..n).map(|i| if i == 1 { None } else { Some(i as f64 / 2.0) }),
    ));
    let lab: ArrayRef = Arc::new(StringArray::from_iter_values(
        (0..n).map(|i| format!("{label}-{}", i % 3)),
    ));
    let schema = Arc::new(Schema::new(vec![
        Field::new("id", ids.data_type().clone(), true),
        Field::new("score", score.data_type().clone(), true),
        Field::new("label", lab.data_type().clone(), true),
    ]));
    let batch = RecordBatch::try_new(schema.clone(), vec![ids, score, lab]).unwrap();
    let mut w =
        parquet::arrow::ArrowWriter::try_new(std::fs::File::create(path).unwrap(), schema, None)
            .unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();
}

async fn table(
    lake: &Lake,
    dir: &std::path::Path,
    s: &TenantScope,
    alias: &str,
    n: i64,
) -> QueryTable {
    let (p, f) = (ProjectId::new(), Uuid::now_v7());
    let path = dir.join(format!("{alias}.parquet"));
    bronze(&path, n, alias);
    let w = lake
        .write_file_table(s, p, f, Uuid::now_v7(), &path)
        .await
        .unwrap();
    QueryTable {
        alias: alias.into(),
        ident: TableIdent::new(namespace_for(s.tenant_id, p), table_name_for(f)),
        snapshot_id: w.snapshot_id,
    }
}

async fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let lake = LakeSettings::Memory {
        root: dir.path().join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let a = table(&lake, dir.path(), &scope(), "visits", 10).await;
    let b = table(&lake, dir.path(), &scope(), "secrets", 3).await;
    Fx {
        lake,
        a,
        b,
        _dir: dir,
    }
}

#[tokio::test]
async fn q01_select_returns_exact_json_values() {
    let f = fx().await;
    let r = f
        .lake
        .query(
            std::slice::from_ref(&f.a),
            "SELECT id, score, label FROM visits WHERE id < 9007199254740993 ORDER BY id",
            QueryLimits::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        r.columns
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["id", "score", "label"]
    );
    assert_eq!(r.rows.len(), 3);
    assert_eq!(
        r.rows[0][0],
        serde_json::json!("9007199254740990"),
        "i64 as exact string"
    );
    assert_eq!(r.rows[2][0], serde_json::json!("9007199254740992"));
    assert_eq!(r.rows[0][1], serde_json::json!(0.0));
    assert!(r.rows[1][1].is_null());
    assert_eq!(r.rows[2][2], serde_json::json!("visits-2"));
    assert!(!r.truncated);
    let agg = f
        .lake
        .query(
            std::slice::from_ref(&f.a),
            "SELECT count(*) AS n, avg(score) FROM data.visits",
            QueryLimits::default(),
        )
        .await
        .unwrap();
    assert_eq!(agg.rows[0][0], serde_json::json!("10"));
}

#[tokio::test]
async fn q02_only_the_given_tables_exist() {
    let f = fx().await;
    let ns_b = f.b.ident.namespace().to_url_string();
    for sql in [
        "SELECT * FROM secrets".to_string(),
        format!("SELECT * FROM {ns_b}.{}", f.b.ident.name()),
        format!("SELECT * FROM lake.{ns_b}.{}", f.b.ident.name()),
        "SELECT * FROM information_schema.tables".to_string(),
    ] {
        let e = f
            .lake
            .query(std::slice::from_ref(&f.a), &sql, QueryLimits::default())
            .await
            .unwrap_err();
        assert!(matches!(e, QueryError::Rejected(_)), "{sql}: {e:?}");
        assert!(!e.to_string().contains("secrets-"), "{e}");
    }
}

#[tokio::test]
async fn q03_writes_ddl_statements_and_file_access_are_refused() {
    let f = fx().await;
    for sql in [
        "INSERT INTO visits VALUES (1, 1.0, 'x')",
        "DELETE FROM visits",
        "UPDATE visits SET label = 'x'",
        "CREATE TABLE t AS SELECT 1",
        "DROP TABLE visits",
        "CREATE EXTERNAL TABLE leak STORED AS CSV LOCATION '/etc/passwd'",
        "COPY (SELECT 1) TO '/tmp/rdl-q03.csv'",
        "SET datafusion.execution.target_partitions = 64",
        "SELECT 1; SELECT 2",
        "EXPLAIN SELECT 1",
        "SELECT * FROM read_csv('/etc/passwd')",
        "SELECT * FROM '/etc/passwd'",
    ] {
        let e = f
            .lake
            .query(std::slice::from_ref(&f.a), sql, QueryLimits::default())
            .await
            .expect_err(sql);
        assert!(
            matches!(e, QueryError::Forbidden(_) | QueryError::Rejected(_)),
            "{sql}: {e:?}"
        );
    }
    assert!(!std::path::Path::new("/tmp/rdl-q03.csv").exists());
    assert!(matches!(
        check_sql("INSERT INTO t VALUES (1)"),
        Err(QueryError::Forbidden(_))
    ));
    assert!(matches!(
        check_sql("SELECT 1; DROP TABLE t"),
        Err(QueryError::Forbidden(_))
    ));
    assert!(check_sql("-- comment\nWITH x AS (SELECT 1) SELECT * FROM x;").is_ok());
    assert!(matches!(
        check_sql(&"x".repeat(70_000)),
        Err(QueryError::Rejected(_))
    ));
}

#[tokio::test]
async fn q04_row_cap_truncates_and_flags_it() {
    let f = fx().await;
    let lim = QueryLimits {
        max_rows: 4,
        ..Default::default()
    };
    let r = f
        .lake
        .query(std::slice::from_ref(&f.a), "SELECT * FROM visits", lim)
        .await
        .unwrap();
    assert_eq!(r.rows.len(), 4);
    assert!(r.truncated);
    let lim = QueryLimits {
        max_rows: 10,
        ..Default::default()
    };
    let r = f
        .lake
        .query(std::slice::from_ref(&f.a), "SELECT * FROM visits", lim)
        .await
        .unwrap();
    assert_eq!(r.rows.len(), 10);
    assert!(!r.truncated, "exactly at the cap is not truncated");
}

#[tokio::test]
async fn q05_memory_limit_fails_cleanly() {
    let f = fx().await;
    let lim = QueryLimits {
        max_memory_bytes: 4 << 20,
        ..Default::default()
    };
    let e = f
        .lake
        .query(&[], "SELECT v % 10000019 AS k, count(*) FROM generate_series(1, 20000000) AS t(v) GROUP BY k ORDER BY k", lim)
        .await
        .unwrap_err();
    assert!(matches!(e, QueryError::MemoryLimit), "{e:?}");
}

#[tokio::test]
async fn q06_deadline_stops_long_queries() {
    let f = fx().await;
    let lim = QueryLimits {
        timeout: Duration::from_millis(300),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let e = f
        .lake
        .query(
            &[],
            "SELECT sum(v) FROM generate_series(1, 5000000000) AS t(v)",
            lim,
        )
        .await
        .unwrap_err();
    assert!(matches!(e, QueryError::Timeout), "{e:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn q07_joins_across_the_callers_tables() {
    let f = fx().await;
    let r = f
        .lake
        .query(
            &[f.a.clone(), f.b.clone()],
            "SELECT count(*) FROM visits v JOIN secrets s ON v.id = s.id",
            QueryLimits::default(),
        )
        .await
        .unwrap();
    assert_eq!(r.rows[0][0], serde_json::json!("3"));
}
