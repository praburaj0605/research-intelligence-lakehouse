//! EN-2.1 (TD-052): reading another organisation's Iceberg REST catalog, against
//! a small fake catalog serving real table metadata. The catalog is untrusted:
//! these tests check what it can make the worker do.

#![allow(clippy::unwrap_used)]

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use rdl_ingest::connectors::safety::{Network, Policy};
use rdl_ingest::connectors::{CatalogSource, ConnectorError, Limits, Source, Tls};
use rdl_lake::external::IcebergRest;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
struct Fake {
    overrides: Value,
    table: Value,
    /// Config the catalog hands out with the table (storage endpoint, ...).
    table_config: Value,
    /// Requests this catalog received.
    hits: Arc<std::sync::atomic::AtomicUsize>,
}

fn fake(overrides: Value, table: &Value, table_config: Value) -> Fake {
    Fake {
        overrides,
        table: table.clone(),
        table_config,
        hits: Default::default(),
    }
}

async fn config(State(f): State<Arc<Fake>>) -> Json<Value> {
    f.hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Json(json!({ "defaults": {}, "overrides": f.overrides }))
}

async fn namespaces(State(f): State<Arc<Fake>>) -> Json<Value> {
    f.hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Json(json!({ "namespaces": [["registry", "public"]] }))
}

async fn tables(Path(ns): Path<String>) -> Json<Value> {
    // Nested namespaces are joined with the unit separator in REST paths.
    assert_eq!(ns, "registry\u{1f}public");
    Json(json!({ "identifiers": [{ "namespace": ["registry", "public"], "name": "students" }] }))
}

async fn table(
    State(f): State<Arc<Fake>>,
    Path((_ns, name)): Path<(String, String)>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if name != "students" {
        return (axum::http::StatusCode::NOT_FOUND, Json(json!({ "error": { "message": "no such table", "type": "NoSuchTableException", "code": 404 } }))).into_response();
    }
    Json(json!({ "metadata-location": "file:///etc/passwd", "metadata": f.table, "config": f.table_config })).into_response()
}

/// Real table metadata: three rows written through the lake to local files.
async fn metadata(dir: &std::path::Path) -> Value {
    use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray};
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let bronze = dir.join("bronze.parquet");
    let ids: ArrayRef = Arc::new(Int64Array::from(vec![1, 2, 3]));
    let names: ArrayRef = Arc::new(StringArray::from(vec!["Ana", "Ben", "Chen"]));
    let batch = RecordBatch::try_from_iter([("id", ids), ("name", names)]).unwrap();
    let mut w = parquet::arrow::ArrowWriter::try_new(
        std::fs::File::create(&bronze).unwrap(),
        batch.schema(),
        None,
    )
    .unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();
    let scope = rdl_core::TenantScope {
        tenant_id: rdl_core::TenantId::new(),
        actor: rdl_core::UserId::new(),
        role: rdl_core::Role::Researcher,
    };
    let (project, file) = (rdl_core::ProjectId::new(), uuid::Uuid::now_v7());
    lake.write_file_table(&scope, project, file, uuid::Uuid::now_v7(), &bronze)
        .await
        .unwrap();
    let t = lake
        .catalog()
        .load_table(&iceberg::TableIdent::new(
            rdl_lake::namespace_for(scope.tenant_id, project),
            rdl_lake::table_name_for(file),
        ))
        .await
        .unwrap();
    serde_json::to_value(t.metadata()).unwrap()
}

async fn serve(f: Fake) -> u16 {
    serve_on("127.0.0.1", f).await
}

async fn serve_on(ip: &str, f: Fake) -> u16 {
    let app = Router::new()
        .route("/cat/v1/config", get(config))
        .route("/cat/v1/namespaces", get(namespaces))
        .route("/cat/v1/namespaces/{ns}/tables", get(tables))
        .route("/cat/v1/namespaces/{ns}/tables/{t}", get(table))
        .with_state(Arc::new(f));
    let l = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    port
}

fn src(port: u16) -> Source {
    Source {
        kind: "iceberg_rest".into(),
        host: "127.0.0.1".into(),
        port,
        database: "wh".into(),
        username: String::new(),
        password: "token-1".into(),
        tls: Tls::Disable,
        path: "/cat".into(),
        oauth_scope: String::new(),
        warehouse: String::new(),
        role_name: String::new(),
        catalogs: None,
        agent: None,
    }
}

/// The fake catalog is on loopback, allowed as an on-premises catalog would be.
fn policy() -> Policy {
    Policy {
        allowed_networks: vec![Network::parse("127.0.0.0/8").unwrap()],
        allow_plaintext: true,
        ..Policy::default()
    }
}

fn limits() -> Limits {
    Limits {
        max_rows: 1000,
        max_bytes: 1 << 20,
        timeout: Duration::from_secs(30),
    }
}

#[tokio::test]
async fn lists_tables_and_refuses_what_the_catalog_should_not_get() {
    let dir = tempfile::tempdir().unwrap();
    let table = metadata(dir.path()).await;
    let catalog = fake(json!({}), &table, json!({}));
    let port = serve(catalog).await;

    // Listing: nested namespace joined with '.', columns from the schema, no cursors.
    let tables = IcebergRest
        .list_tables(&src(port), &policy(), Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(tables.len(), 1);
    assert_eq!(
        (tables[0].schema.as_str(), tables[0].name.as_str()),
        ("registry.public", "students")
    );
    let cols: Vec<_> = tables[0]
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.source_type.as_str(), c.cursor))
        .collect();
    assert_eq!(cols, vec![("id", "long", false), ("name", "string", false)]);

    // The connection's own host must pass the policy.
    let err = IcebergRest
        .list_tables(&src(port), &Policy::default(), Duration::from_secs(10))
        .await
        .unwrap_err();
    assert!(matches!(err, ConnectorError::NotAllowed(_)), "{err}");

    // The catalog's data lives in local files: the worker must not read them.
    let out = dir.path().join("out.parquet");
    let err = IcebergRest
        .export(
            &src(port),
            &policy(),
            "registry.public",
            "students",
            limits(),
            &out,
        )
        .await
        .unwrap_err();
    assert!(
        !out.exists() || std::fs::metadata(&out).unwrap().len() < 100,
        "nothing may be exported from local files"
    );
    assert!(matches!(err, ConnectorError::Source(_)), "{err}");

    // A missing table says so.
    let err = IcebergRest
        .export(
            &src(port),
            &policy(),
            "registry.public",
            "nope",
            limits(),
            &out,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ConnectorError::NotFound(_)), "{err}");

    // A storage endpoint on a private address is refused.
    let port2 = serve(fake(
        json!({}),
        &table,
        json!({ "s3.endpoint": "http://10.0.0.7:9000" }),
    ))
    .await;
    let err = IcebergRest
        .export(
            &src(port2),
            &policy(),
            "registry.public",
            "students",
            limits(),
            &out,
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("Storage endpoint refused"),
        "{err}"
    );
}

#[tokio::test]
async fn an_overridden_catalog_address_must_pass_the_policy() {
    let dir = tempfile::tempdir().unwrap();
    let table = metadata(dir.path()).await;
    // Only the configured catalog's address is allowed.
    let only_it = Policy {
        allowed_networks: vec![Network::parse("127.0.0.1/32").unwrap()],
        allow_plaintext: true,
        ..Policy::default()
    };

    // Overriding the URI to an allowed address works.
    let ok = serve(fake(json!({}), &table, json!({}))).await;
    let to_ok = serve(fake(
        json!({ "uri": format!("http://127.0.0.1:{ok}/cat") }),
        &table,
        json!({}),
    ))
    .await;
    assert_eq!(
        IcebergRest
            .list_tables(&src(to_ok), &only_it, Duration::from_secs(10))
            .await
            .unwrap()
            .len(),
        1
    );

    // Overriding it to an address the policy does not allow (here 127.0.0.2, a
    // stand-in for an internal service) is refused: that server is never contacted.
    let internal = fake(json!({}), &table, json!({}));
    let hits = internal.hits.clone();
    let internal_port = serve_on("127.0.0.2", internal).await;
    for uri in [
        format!("http://127.0.0.2:{internal_port}/cat"),
        format!("http://[::ffff:127.0.0.2]:{internal_port}/cat"),
    ] {
        let evil = serve(fake(json!({ "uri": uri }), &table, json!({}))).await;
        let r = IcebergRest
            .list_tables(&src(evil), &only_it, Duration::from_secs(10))
            .await;
        assert!(
            r.is_err(),
            "an overridden address outside the policy must be refused"
        );
    }
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the internal address must never be contacted"
    );

    // The same for a host name: it is resolved through the policy. Here the
    // catalog is the allowed one (127.0.0.2) and points at `localhost`.
    let only_2 = Policy {
        allowed_networks: vec![Network::parse("127.0.0.2/32").unwrap()],
        allow_plaintext: true,
        ..Policy::default()
    };
    let local = fake(json!({}), &table, json!({}));
    let local_hits = local.hits.clone();
    let local_port = serve(local).await;
    let evil = serve_on(
        "127.0.0.2",
        fake(
            json!({ "uri": format!("http://localhost:{local_port}/cat") }),
            &table,
            json!({}),
        ),
    )
    .await;
    let mut s = src(evil);
    s.host = "127.0.0.2".into();
    assert!(
        IcebergRest
            .list_tables(&s, &only_2, Duration::from_secs(10))
            .await
            .is_err()
    );
    assert_eq!(
        local_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "a name resolving outside the policy must never be contacted"
    );
}
