//! US-6.2 against an Iceberg REST catalog (Lakekeeper) and S3 (RustFS).
//! Runs only when `RDL_LAKE_TEST_REST_URI` is set (CI). Env:
//! `RDL_LAKE_TEST_REST_URI` (…/catalog), `RDL_LAKE_TEST_WAREHOUSE`,
//! `RDL_LAKE_TEST_TABLE_ROOT` (s3://bucket), `RDL_LAKE_TEST_S3_ENDPOINT`.

#![allow(clippy::unwrap_used)]

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray};
use arrow::datatypes::{Field, Schema};
use object_store::ObjectStoreExt;
use object_store::aws::AmazonS3Builder;
use object_store::path::Path as ObjPath;
use rdl_core::{ProjectId, Role, TenantId, TenantScope, UserId};
use rdl_lake::{Lake, LakeSettings, namespace_for, table_name_for};
use std::sync::Arc;
use uuid::Uuid;

struct Env {
    uri: String,
    warehouse: String,
    endpoint: String,
}

fn env() -> Option<Env> {
    Some(Env {
        uri: std::env::var("RDL_LAKE_TEST_REST_URI").ok()?,
        warehouse: std::env::var("RDL_LAKE_TEST_WAREHOUSE").unwrap_or_else(|_| "rdl".into()),
        endpoint: std::env::var("RDL_LAKE_TEST_S3_ENDPOINT")
            .unwrap_or_else(|_| "http://127.0.0.1:9000".into()),
    })
}

async fn lake(e: &Env) -> Lake {
    LakeSettings::Rest {
        uri: e.uri.clone(),
        warehouse: e.warehouse.clone(),
        table_root: std::env::var("RDL_LAKE_TEST_TABLE_ROOT").ok(),
        token: None,
        credential: None,
        oauth2_server_uri: None,
    }
    .connect()
    .await
    .unwrap()
    .unwrap()
}

fn scope() -> TenantScope {
    TenantScope {
        tenant_id: TenantId::new(),
        actor: UserId::new(),
        role: Role::Researcher,
    }
}

fn bronze(dir: &std::path::Path, secret: &str) -> std::path::PathBuf {
    let path = dir.join(format!("{secret}.parquet"));
    let ids: ArrayRef = Arc::new(Int64Array::from(vec![1, 2, 3]));
    let s: ArrayRef = Arc::new(StringArray::from(vec![secret; 3]));
    let schema = Arc::new(Schema::new(vec![
        Field::new("id", ids.data_type().clone(), true),
        Field::new("secret", s.data_type().clone(), true),
    ]));
    let batch = RecordBatch::try_new(schema.clone(), vec![ids, s]).unwrap();
    let mut w =
        parquet::arrow::ArrowWriter::try_new(std::fs::File::create(&path).unwrap(), schema, None)
            .unwrap();
    w.write(&batch).unwrap();
    w.close().unwrap();
    path
}

/// What `loadTable` returns with vended credentials (raw REST, as an external
/// engine would see it).
struct Vended {
    metadata_location: String,
    key: String,
    secret: String,
    token: String,
}

async fn load_vended(e: &Env, ns: &str, table: &str) -> Vended {
    let http = reqwest::Client::new();
    let cfg: serde_json::Value = http
        .get(format!("{}/v1/config?warehouse={}", e.uri, e.warehouse))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let prefix = cfg["overrides"]["prefix"]
        .as_str()
        .or(cfg["defaults"]["prefix"].as_str())
        .unwrap()
        .to_string();
    let body: serde_json::Value = http
        .get(format!(
            "{}/v1/{prefix}/namespaces/{ns}/tables/{table}",
            e.uri
        ))
        .header("X-Iceberg-Access-Delegation", "vended-credentials")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let creds = body["storage-credentials"]
        .get(0)
        .map(|c| c["config"].clone())
        .unwrap_or_else(|| body["config"].clone());
    let s = |k: &str| {
        creds[k]
            .as_str()
            .unwrap_or_else(|| panic!("vended config lacks {k}"))
            .to_string()
    };
    Vended {
        metadata_location: body["metadata-location"].as_str().unwrap().to_string(),
        key: s("s3.access-key-id"),
        secret: s("s3.secret-access-key"),
        token: s("s3.session-token"),
    }
}

fn split(url: &str) -> (String, String) {
    let rest = url.strip_prefix("s3://").unwrap();
    let (bucket, key) = rest.split_once('/').unwrap();
    (bucket.to_string(), key.to_string())
}

#[tokio::test]
async fn rest_catalog_writes_tenant_tables_with_vended_credentials() {
    let Some(e) = env() else {
        eprintln!("skipped: RDL_LAKE_TEST_REST_URI not set");
        return;
    };
    let lake = lake(&e).await;
    let dir = tempfile::tempdir().unwrap();
    let (s, project, file) = (scope(), ProjectId::new(), Uuid::now_v7());
    let w = lake
        .write_file_table(
            &s,
            project,
            file,
            Uuid::now_v7(),
            &bronze(dir.path(), "alpha"),
        )
        .await
        .unwrap();
    assert_eq!(w.rows, 3);
    let again = lake
        .write_file_table(
            &s,
            project,
            file,
            Uuid::now_v7(),
            &bronze(dir.path(), "alpha"),
        )
        .await
        .unwrap();
    assert!(again.reused && again.snapshot_id == w.snapshot_id);
    eprintln!("RDL-LAKE rest: location={}", w.location);
    if let Ok(root) = std::env::var("RDL_LAKE_TEST_TABLE_ROOT") {
        let prefix = format!(
            "{}/tenants/{}/projects/{}/silver/tables/",
            root.trim_end_matches('/'),
            s.tenant_id.as_uuid(),
            project.as_uuid()
        );
        assert!(
            w.location.starts_with(&prefix),
            "{} under {prefix}",
            w.location
        );
    }
}

/// KI-022: credentials vended for tenant A's table must not open tenant B's objects.
#[tokio::test]
async fn vended_credentials_are_scoped_to_their_table() {
    let Some(e) = env() else {
        eprintln!("skipped: RDL_LAKE_TEST_REST_URI not set");
        return;
    };
    let lake = lake(&e).await;
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (scope(), scope());
    let (pa, pb) = (ProjectId::new(), ProjectId::new());
    let (fa, fb) = (Uuid::now_v7(), Uuid::now_v7());
    lake.write_file_table(&a, pa, fa, Uuid::now_v7(), &bronze(dir.path(), "tenant-a"))
        .await
        .unwrap();
    lake.write_file_table(&b, pb, fb, Uuid::now_v7(), &bronze(dir.path(), "tenant-b"))
        .await
        .unwrap();

    let va = load_vended(
        &e,
        &namespace_for(a.tenant_id, pa).to_url_string(),
        &table_name_for(fa),
    )
    .await;
    let vb = load_vended(
        &e,
        &namespace_for(b.tenant_id, pb).to_url_string(),
        &table_name_for(fb),
    )
    .await;
    let (bucket, key_a) = split(&va.metadata_location);
    let (_, key_b) = split(&vb.metadata_location);
    let store = AmazonS3Builder::new()
        .with_endpoint(&e.endpoint)
        .with_allow_http(true)
        .with_virtual_hosted_style_request(false)
        .with_region("us-east-1")
        .with_bucket_name(&bucket)
        .with_access_key_id(&va.key)
        .with_secret_access_key(&va.secret)
        .with_token(&va.token)
        .build()
        .unwrap();

    // Positive control: A's credentials read A's metadata.
    store
        .get(&ObjPath::from(key_a.as_str()))
        .await
        .expect("own table readable");
    // B's metadata, a write into B's table, and the bucket root: all denied.
    let read_b = store.get(&ObjPath::from(key_b.as_str())).await;
    eprintln!(
        "KI-022 read B with A's credentials: {:?}",
        read_b.as_ref().err().map(|e| e.to_string())
    );
    assert!(
        read_b.is_err(),
        "tenant A's vended credentials read tenant B's table metadata"
    );
    let b_dir = key_b.rsplit_once("/metadata/").unwrap().0;
    let write_b = store
        .put(
            &ObjPath::from(format!("{b_dir}/data/ki022-probe.parquet")),
            b"x".to_vec().into(),
        )
        .await;
    assert!(
        write_b.is_err(),
        "tenant A's vended credentials wrote into tenant B's table"
    );
    let outside = store.get(&ObjPath::from("tenants/ki022-probe")).await;
    assert!(outside.is_err());
    let _ = vb.key;
}

/// EN-2.1 (TD-052): the CI catalog plays another organisation's catalog. A table
/// written there is copied in through `IcebergRest` with vended credentials,
/// under a policy that allows the CI networks.
#[tokio::test]
async fn an_external_rest_catalog_table_is_copied_in() {
    use rdl_ingest::connectors::safety::{Network, Policy};
    use rdl_ingest::connectors::{CatalogSource, Limits, Source, Tls};
    let Some(e) = env() else {
        eprintln!("skipped: RDL_LAKE_TEST_REST_URI not set");
        return;
    };
    let lake = lake(&e).await;
    let (s, project, file) = (scope(), ProjectId::new(), Uuid::now_v7());
    let dir = tempfile::tempdir().unwrap();
    lake.write_file_table(
        &s,
        project,
        file,
        Uuid::now_v7(),
        &bronze(dir.path(), "external"),
    )
    .await
    .unwrap();

    let url = reqwest::Url::parse(&e.uri).unwrap();
    let src = Source {
        kind: "iceberg_rest".into(),
        host: url.host_str().unwrap().into(),
        port: url.port_or_known_default().unwrap(),
        database: e.warehouse.clone(),
        username: String::new(),
        password: "unused-in-ci".into(),
        tls: if url.scheme() == "http" {
            Tls::Disable
        } else {
            Tls::VerifyFull
        },
        path: url.path().trim_end_matches('/').into(),
        oauth_scope: String::new(),
        warehouse: String::new(),
        role_name: String::new(),
        catalogs: None,
        agent: None,
    };
    let ci = [
        "127.0.0.0/8",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
    ];
    let policy = Policy {
        allowed_networks: ci.iter().map(|n| Network::parse(n).unwrap()).collect(),
        allow_plaintext: true,
        ..Policy::default()
    };
    let ns = namespace_for(s.tenant_id, project).inner().join(".");
    let tables = rdl_lake::external::IcebergRest
        .list_tables(&src, &policy, std::time::Duration::from_secs(30))
        .await
        .unwrap();
    assert!(
        tables
            .iter()
            .any(|t| t.schema == ns && t.name == table_name_for(file)),
        "listed: {tables:?}"
    );

    let out = dir.path().join("copy.parquet");
    let limits = Limits {
        max_rows: 100,
        max_bytes: 1 << 20,
        timeout: std::time::Duration::from_secs(60),
    };
    let got = rdl_lake::external::IcebergRest
        .export(&src, &policy, &ns, &table_name_for(file), limits, &out)
        .await
        .unwrap();
    assert_eq!(got.rows, 3);
    let rows: usize = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
        std::fs::File::open(&out).unwrap(),
    )
    .unwrap()
    .build()
    .unwrap()
    .map(|b| b.unwrap().num_rows())
    .sum();
    assert_eq!(rows, 3);

    // The same catalog, but the policy allows no private networks: refused.
    assert!(
        rdl_lake::external::IcebergRest
            .list_tables(&src, &Policy::default(), std::time::Duration::from_secs(10))
            .await
            .is_err()
    );
}
