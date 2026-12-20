//! Tables from another organisation's Iceberg REST catalog (EN-2.1, TD-052):
//! Polaris / Snowflake Open Catalog, Unity Catalog, Lakekeeper, Nessie, ...
//! A table is copied in whole: its current snapshot is scanned and written to
//! Parquet, which then goes through the normal import pipeline (TD-051).
//!
//! The catalog and its storage are untrusted endpoints, so every host either of
//! them makes us contact goes through the connector [`Policy`]: the HTTP client
//! resolves names only through the policy (an overridden `uri` or a token
//! endpoint included) and follows no redirects; storage endpoints handed out in
//! table configs are checked the same way, and the worker's own cloud
//! credentials are never used for them.

use futures::TryStreamExt;
use iceberg::io::{
    S3_ASSUME_ROLE_ARN, S3_ASSUME_ROLE_EXTERNAL_ID, S3_ASSUME_ROLE_SESSION_NAME,
    S3_DISABLE_CONFIG_LOAD, S3_DISABLE_EC2_METADATA, S3_ENDPOINT, Storage, StorageConfig,
    StorageFactory,
};
use iceberg::{Catalog, CatalogBuilder, NamespaceIdent, TableIdent};
use iceberg_storage_opendal::OpenDalStorageFactory;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use rdl_ingest::connectors::safety::Policy;
use rdl_ingest::connectors::{
    CatalogSource, ConnectorError, Exported, Limits, Source, SourceColumn, SourceTable, Tls,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// Namespaces walked when listing, and tables described.
const MAX_NAMESPACES: usize = 200;
const MAX_TABLES: usize = 200;

/// The [`CatalogSource`] the worker and API plug into connector settings.
#[derive(Debug, Default)]
pub struct IcebergRest;

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl CatalogSource for IcebergRest {
    fn list_tables<'a>(
        &'a self,
        src: &'a Source,
        policy: &'a Policy,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<Vec<SourceTable>, ConnectorError>> {
        Box::pin(list(src, policy, timeout))
    }

    fn export<'a>(
        &'a self,
        src: &'a Source,
        policy: &'a Policy,
        namespace: &'a str,
        table: &'a str,
        limits: Limits,
        out: &'a Path,
    ) -> BoxFuture<'a, Result<Exported, ConnectorError>> {
        Box::pin(export(src, policy, namespace, table, limits, out))
    }
}

fn source_err(e: iceberg::Error) -> ConnectorError {
    // The message and its root cause (a policy refusal, say). Neither carries
    // secrets: tokens travel in headers and request bodies, never in messages.
    let mut msg = format!("The catalog refused: {}", e.message());
    let mut cause = std::error::Error::source(&e);
    let mut root = None;
    while let Some(c) = cause {
        root = Some(c);
        cause = c.source();
    }
    if let Some(root) = root {
        msg.push_str(" (");
        msg.extend(root.to_string().chars().take(300));
        msg.push(')');
    }
    ConnectorError::Source(msg)
}

/// The catalog URL: `https://host:port/path` (plain `http` only if allowed).
pub(crate) fn catalog_uri(src: &Source) -> String {
    let scheme = if src.tls == Tls::Disable {
        "http"
    } else {
        "https"
    };
    let host = if src.host.contains(':') && !src.host.starts_with('[') {
        format!("[{}]", src.host)
    } else {
        src.host.clone()
    };
    format!(
        "{scheme}://{host}:{}{}",
        src.port,
        src.path.trim_end_matches('/')
    )
}

/// Resolves every host name through the connector policy.
struct PolicyResolver(Arc<Policy>);

impl reqwest012::dns::Resolve for PolicyResolver {
    fn resolve(&self, name: reqwest012::dns::Name) -> reqwest012::dns::Resolving {
        let policy = self.0.clone();
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs = policy
                .check(&host, 0, false)
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            Ok(Box::new(addrs.into_iter()) as reqwest012::dns::Addrs)
        })
    }
}

/// Proxy host every refused request is sent to: under `.invalid`, so it never
/// resolves and the request fails before any connection is made.
const REFUSED: &str = "http://refused-by-connector-policy.invalid";

/// reqwest resolves host names through [`PolicyResolver`] but connects to IP
/// literals directly, so URLs with an IP address (an overridden catalog `uri`,
/// say) are checked here, per request, before connecting.
fn ip_gate(policy: Arc<Policy>) -> reqwest012::Proxy {
    reqwest012::Proxy::custom(move |url| {
        let host = url.host_str()?;
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        if bare.parse::<std::net::IpAddr>().is_err() {
            return None; // a name: the resolver checks it
        }
        let port = url.port_or_known_default().unwrap_or(443);
        match policy.check_blocking(bare, port, url.scheme() == "http") {
            Ok(_) => None,
            Err(_) => Some(REFUSED),
        }
    })
}

/// S3 storage whose endpoint passed the policy, using only vended credentials.
#[derive(Debug, Default, Serialize, Deserialize)]
struct CheckedS3 {
    #[serde(skip)]
    policy: Arc<Policy>,
}

#[typetag::serde(name = "RdlCheckedS3")]
impl StorageFactory for CheckedS3 {
    fn build(&self, config: &StorageConfig) -> iceberg::Result<Arc<dyn Storage>> {
        let refuse = |m: String| iceberg::Error::new(iceberg::ErrorKind::DataInvalid, m);
        let mut props = config.props().clone();
        props = checked_storage_props(&self.policy, std::mem::take(&mut props)).map_err(refuse)?;
        OpenDalStorageFactory::S3 {
            customized_credential_load: None,
        }
        .build(&StorageConfig::from_props(props))
    }
}

/// Storage properties from a catalog, made safe: the endpoint must pass the
/// policy (and use https unless plaintext is allowed), role assumption is
/// dropped, and ambient credentials (environment, files, instance metadata) are
/// never loaded, so only credentials the catalog vended are used.
pub(crate) fn checked_storage_props(
    policy: &Policy,
    mut props: HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    if let Some(endpoint) = props.get(S3_ENDPOINT) {
        let url = reqwest012::Url::parse(endpoint)
            .map_err(|_| "The catalog gave an invalid storage endpoint.".to_string())?;
        let plaintext = match url.scheme() {
            "https" => false,
            "http" => true,
            _ => return Err("The catalog gave an invalid storage endpoint.".into()),
        };
        let host = url
            .host_str()
            .ok_or_else(|| "The catalog gave an invalid storage endpoint.".to_string())?;
        let port = url.port_or_known_default().unwrap_or(443);
        let addrs = policy
            .check_blocking(host, port, plaintext)
            .map_err(|e| format!("Storage endpoint refused: {e}"))?;
        // KI-039(a): the storage client resolves the name again by itself. Over
        // plain http, send it to the address just checked, so a changed DNS
        // answer cannot move the request. Over https a changed answer fails the
        // certificate check (the client verifies the catalog's host name)
        // before any request is sent.
        if plaintext && host.parse::<std::net::IpAddr>().is_err() && !host.starts_with('[') {
            let ip = addrs[0].ip();
            let mut pinned = url.clone();
            pinned
                .set_ip_host(ip)
                .map_err(|()| "The catalog gave an invalid storage endpoint.".to_string())?;
            let pinned = pinned.as_str().trim_end_matches('/').to_string();
            let keep_slash = endpoint.ends_with('/');
            props.insert(
                S3_ENDPOINT.into(),
                if keep_slash {
                    format!("{pinned}/")
                } else {
                    pinned
                },
            );
        }
    }
    for k in [
        S3_ASSUME_ROLE_ARN,
        S3_ASSUME_ROLE_EXTERNAL_ID,
        S3_ASSUME_ROLE_SESSION_NAME,
    ] {
        props.remove(k);
    }
    props.insert(S3_DISABLE_EC2_METADATA.into(), "true".into());
    props.insert(S3_DISABLE_CONFIG_LOAD.into(), "true".into());
    Ok(props)
}

async fn open(
    src: &Source,
    policy: &Policy,
    timeout: Duration,
) -> Result<impl Catalog, ConnectorError> {
    // Fail early, with the policy's own message, for the configured host.
    policy
        .check(&src.host, src.port, src.tls == Tls::Disable)
        .await
        .map_err(ConnectorError::NotAllowed)?;
    let policy = Arc::new(policy.clone());
    let client = reqwest012::Client::builder()
        .dns_resolver(Arc::new(PolicyResolver(policy.clone())))
        .proxy(ip_gate(policy.clone()))
        .redirect(reqwest012::redirect::Policy::none())
        .https_only(src.tls != Tls::Disable)
        .danger_accept_invalid_certs(src.tls == Tls::Require)
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .build()
        .map_err(|e| ConnectorError::Connect(e.to_string()))?;
    let mut props = HashMap::from([
        ("uri".to_string(), catalog_uri(src)),
        ("warehouse".to_string(), src.database.clone()),
        (
            "header.X-Iceberg-Access-Delegation".to_string(),
            "vended-credentials".to_string(),
        ),
    ]);
    if src.username.is_empty() {
        props.insert("token".into(), src.password.clone());
    } else {
        props.insert(
            "credential".into(),
            format!("{}:{}", src.username, src.password),
        );
    }
    if !src.oauth_scope.is_empty() {
        props.insert("scope".into(), src.oauth_scope.clone());
    }
    iceberg_catalog_rest::RestCatalogBuilder::default()
        .with_client(client)
        .with_storage_factory(Arc::new(CheckedS3 { policy }))
        .load("source", props)
        .await
        .map_err(|e| {
            ConnectorError::Connect(format!("Could not open the catalog: {}", e.message()))
        })
}

/// `a.b` → namespace `[a, b]`.
fn namespace(ns: &str) -> Result<NamespaceIdent, ConnectorError> {
    NamespaceIdent::from_strs(ns.split('.'))
        .map_err(|_| ConnectorError::NotFound(format!("{ns} is not a namespace.")))
}

async fn list(
    src: &Source,
    policy: &Policy,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let catalog = open(src, policy, timeout).await?;
    let mut queue = catalog.list_namespaces(None).await.map_err(source_err)?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    while let Some(ns) = queue.pop() {
        if !seen.insert(ns.clone()) {
            continue;
        }
        if seen.len() > MAX_NAMESPACES || out.len() >= MAX_TABLES {
            break;
        }
        // Nested namespaces, where the catalog supports them: only true children,
        // so a catalog cannot keep the walk going in circles.
        if let Ok(children) = catalog.list_namespaces(Some(&ns)).await {
            queue.extend(
                children
                    .into_iter()
                    .filter(|c| c.len() > ns.len() && c.starts_with(&ns[..])),
            );
        }
        for ident in catalog.list_tables(&ns).await.map_err(source_err)? {
            if out.len() >= MAX_TABLES {
                break;
            }
            let Ok(table) = catalog.load_table(&ident).await else {
                continue;
            };
            let schema = table.metadata().current_schema();
            out.push(SourceTable {
                schema: ns.clone().inner().join("."),
                name: ident.name().to_string(),
                columns: schema
                    .as_struct()
                    .fields()
                    .iter()
                    .map(|f| SourceColumn {
                        name: f.name.clone(),
                        source_type: f.field_type.to_string(),
                        cursor: false,
                    })
                    .collect(),
            });
        }
    }
    out.sort_by(|a, b| (&a.schema, &a.name).cmp(&(&b.schema, &b.name)));
    Ok(out)
}

async fn export(
    src: &Source,
    policy: &Policy,
    ns: &str,
    name: &str,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    let catalog = open(src, policy, limits.timeout).await?;
    let ident = TableIdent::new(namespace(ns)?, name.to_string());
    let table = match catalog.load_table(&ident).await {
        Ok(t) => t,
        Err(e) if e.kind() == iceberg::ErrorKind::TableNotFound => {
            return Err(ConnectorError::NotFound(format!(
                "{ns}.{name} was not found, or this connection cannot read it."
            )));
        }
        Err(e) => return Err(source_err(e)),
    };
    let scan = table.scan().select_all().build().map_err(source_err)?;
    let schema = Arc::new(
        iceberg::arrow::schema_to_arrow_schema(table.metadata().current_schema())
            .map_err(source_err)?,
    );
    let file = std::fs::File::create(out).map_err(|e| ConnectorError::Io(e.to_string()))?;
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .build();
    let mut writer = ArrowWriter::try_new(file, schema, Some(props))
        .map_err(|e| ConnectorError::Io(e.to_string()))?;
    let mut rows = 0u64;
    let mut stream = scan.to_arrow().await.map_err(source_err)?;
    while let Some(batch) = stream.try_next().await.map_err(source_err)? {
        rows += batch.num_rows() as u64;
        if rows > limits.max_rows {
            return Err(ConnectorError::TooLarge(format!(
                "The table has more than {} rows.",
                limits.max_rows
            )));
        }
        writer
            .write(&batch)
            .map_err(|e| ConnectorError::Io(e.to_string()))?;
        if writer.bytes_written() as u64 + writer.in_progress_size() as u64 > limits.max_bytes {
            return Err(ConnectorError::TooLarge(format!(
                "The table is larger than {} MB.",
                limits.max_bytes / (1024 * 1024)
            )));
        }
    }
    writer
        .close()
        .map_err(|e| ConnectorError::Io(e.to_string()))?;
    Ok(Exported {
        rows,
        max_cursor: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdl_ingest::connectors::safety::Network;

    fn src(host: &str, tls: Tls, path: &str) -> Source {
        Source {
            kind: "iceberg_rest".into(),
            host: host.into(),
            port: 8181,
            database: "wh".into(),
            username: String::new(),
            password: "t".into(),
            tls,
            path: path.into(),
            oauth_scope: String::new(),
            warehouse: String::new(),
            role_name: String::new(),
            catalogs: None,
            agent: None,
        }
    }

    #[test]
    fn builds_the_catalog_uri() {
        assert_eq!(
            catalog_uri(&src("cat.example.org", Tls::VerifyFull, "/api/catalog/")),
            "https://cat.example.org:8181/api/catalog"
        );
        assert_eq!(
            catalog_uri(&src("2001:db8::1", Tls::Disable, "")),
            "http://[2001:db8::1]:8181"
        );
    }

    #[test]
    fn storage_props_are_checked_and_stripped() {
        let strict = Policy::default();
        let props = |ep: &str| {
            HashMap::from([
                (S3_ENDPOINT.to_string(), ep.to_string()),
                (
                    S3_ASSUME_ROLE_ARN.to_string(),
                    "arn:aws:iam::1:role/x".to_string(),
                ),
                ("s3.access-key-id".to_string(), "vended".to_string()),
            ])
        };
        for bad in [
            "http://169.254.169.254",
            "https://10.0.0.5:9000",
            "https://127.0.0.1",
            "ftp://1.1.1.1",
            "not a url",
        ] {
            assert!(
                checked_storage_props(&strict, props(bad)).is_err(),
                "{bad} must be refused"
            );
        }
        // Plain http to a public address needs plaintext to be allowed.
        assert!(checked_storage_props(&strict, props("http://8.8.8.8")).is_err());
        let ok = checked_storage_props(&strict, props("https://8.8.8.8")).unwrap();
        assert!(!ok.contains_key(S3_ASSUME_ROLE_ARN));
        assert_eq!(ok[S3_DISABLE_EC2_METADATA], "true");
        assert_eq!(ok[S3_DISABLE_CONFIG_LOAD], "true");
        assert_eq!(ok["s3.access-key-id"], "vended");
        // No endpoint (AWS default): still stripped.
        let none = checked_storage_props(
            &strict,
            HashMap::from([(S3_ASSUME_ROLE_ARN.to_string(), "x".to_string())]),
        )
        .unwrap();
        assert!(!none.contains_key(S3_ASSUME_ROLE_ARN));
        // An operator-allowed network passes.
        let lan = Policy {
            allowed_networks: vec![Network::parse("10.0.0.0/8").unwrap()],
            allow_plaintext: true,
            ..Policy::default()
        };
        assert!(checked_storage_props(&lan, props("http://10.0.0.5:9000")).is_ok());

        // KI-039(a): a plain-http name is sent to the address that was checked;
        // https keeps the name (its certificate is checked against it).
        let local = Policy {
            // `localhost` resolves to ::1 as well as 127.0.0.1 on some machines (CI runners).
            allowed_networks: vec![
                Network::parse("127.0.0.0/8").unwrap(),
                Network::parse("::1/128").unwrap(),
            ],
            allow_plaintext: true,
            ..Policy::default()
        };
        let loopback = |e: &str, port: &str| {
            [
                format!("http://127.0.0.1{port}"),
                format!("http://[::1]{port}"),
            ]
            .contains(&e.to_string())
        };
        let pinned = checked_storage_props(&local, props("http://localhost:9000")).unwrap();
        assert!(
            loopback(&pinned[S3_ENDPOINT], ":9000"),
            "{}",
            pinned[S3_ENDPOINT]
        );
        let pinned = checked_storage_props(&local, props("http://localhost")).unwrap();
        assert!(
            loopback(&pinned[S3_ENDPOINT], ""),
            "port 80 stays the default: {}",
            pinned[S3_ENDPOINT]
        );
        let named = checked_storage_props(&strict, props("https://8.8.8.8")).unwrap();
        assert_eq!(named[S3_ENDPOINT], "https://8.8.8.8");
    }
}
