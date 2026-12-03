//! Database connectors (EN-1.1, TD-051): list a source database's tables and
//! export one table (all rows, or rows after a cursor) to a Parquet file. The
//! export then enters the normal ingestion pipeline as a virtual upload.
//!
//! Safety: hosts are checked by [`safety::Policy`] and the connection goes to
//! the checked address; sessions are read-only with a statement timeout; the
//! only SQL sent is built here from identifiers the source itself listed
//! (quoted per dialect) — never from user input; rows and bytes are capped.

pub mod files;
pub mod job;
pub mod safety;
pub mod sink;

mod bigquery;
mod databricks;
#[cfg(feature = "mysql")]
mod mysql;
#[cfg(feature = "oracle")]
mod oracle;
mod postgres;
mod snowflake;
pub use snowflake::decrypt_private_key;
#[cfg(feature = "sqlserver")]
mod sqlserver;

use serde::{Deserialize, Serialize};
use sink::{Kind, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum ConnectorError {
    #[error("{0}")]
    NotAllowed(String),
    #[error("{0}")]
    Connect(String),
    #[error("{0}")]
    Source(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("could not write the export: {0}")]
    Io(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tls {
    /// Encrypted, and the server's certificate must match the host name.
    VerifyFull,
    /// Encrypted, without checking the certificate (self-signed servers).
    Require,
    /// Not encrypted (only if the deployment allows it).
    Disable,
}

impl Tls {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "verify_full" => Self::VerifyFull,
            "require" => Self::Require,
            "disable" => Self::Disable,
            _ => return None,
        })
    }
}

#[derive(Clone)]
pub struct Source {
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    pub password: String,
    pub tls: Tls,
    /// URL path of an Iceberg REST catalog; empty for databases.
    pub path: String,
    /// OAuth2 scope for an Iceberg REST catalog; empty = default.
    pub oauth_scope: String,
    /// Snowflake warehouse and role (TD-063); empty otherwise.
    pub warehouse: String,
    pub role_name: String,
    /// Reads Iceberg catalogs (EN-2.1); `None` where this build has none.
    pub catalogs: Option<Arc<dyn CatalogSource>>,
    /// Read through an on-premises agent (EN-1.4, TD-064): the platform never
    /// connects; tables are what the agent last reported.
    pub agent: Option<AgentSource>,
}

#[derive(Debug, Clone)]
pub struct AgentSource {
    pub agent_id: uuid::Uuid,
    pub tables: Option<Vec<SourceTable>>,
}

impl Source {
    /// A stored connection with its opened password.
    pub fn from_connection(
        c: &rdl_db::DataConnection,
        password: String,
        catalogs: Option<Arc<dyn CatalogSource>>,
    ) -> Self {
        Source {
            kind: c.kind.clone(),
            host: c.host.clone(),
            port: c.port as u16,
            database: c.database_name.clone(),
            username: c.username.clone(),
            password,
            tls: Tls::parse(&c.tls).unwrap_or(Tls::VerifyFull),
            path: c.path.clone(),
            oauth_scope: c.oauth_scope.clone(),
            warehouse: c.warehouse.clone(),
            role_name: c.role_name.clone(),
            catalogs,
            agent: c.agent_id.map(|agent_id| AgentSource {
                agent_id,
                tables: c
                    .agent_tables
                    .clone()
                    .and_then(|v| serde_json::from_value(v).ok()),
            }),
        }
    }
}

type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// A source read through a lakehouse catalog instead of SQL (`iceberg_rest`,
/// EN-2.1, TD-052). Implemented in `rdl-lake`, which owns the Iceberg crates;
/// tables are exported whole, under the same policy and limits as databases.
pub trait CatalogSource: Send + Sync {
    fn list_tables<'a>(
        &'a self,
        src: &'a Source,
        policy: &'a safety::Policy,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<Vec<SourceTable>, ConnectorError>>;
    fn export<'a>(
        &'a self,
        src: &'a Source,
        policy: &'a safety::Policy,
        namespace: &'a str,
        table: &'a str,
        limits: Limits,
        out: &'a Path,
    ) -> BoxFuture<'a, Result<Exported, ConnectorError>>;
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Source")
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("database", &self.database)
            .field("username", &self.username)
            .field("password", &"***")
            .field("tls", &self.tls)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_rows: u64,
    pub max_bytes: u64,
    /// Per statement on the source.
    pub timeout: Duration,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SourceColumn {
    pub name: String,
    /// The source's own type name.
    pub source_type: String,
    /// Usable as the cursor of an incremental import (whole numbers, dates, timestamps).
    pub cursor: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SourceTable {
    pub schema: String,
    pub name: String,
    pub columns: Vec<SourceColumn>,
}

/// An incremental import's position: rows with `column` greater than `after`.
#[derive(Debug, Clone)]
pub struct Cursor {
    pub column: String,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Exported {
    pub rows: u64,
    /// Greatest cursor value exported (the next run starts after it).
    pub max_cursor: Option<String>,
}

/// A source column with the kind it is exported as.
#[derive(Debug, Clone)]
pub(crate) struct Col {
    pub name: String,
    #[cfg_attr(not(any(feature = "mysql", feature = "sqlserver")), allow(dead_code))]
    pub source_type: String,
    pub kind: Kind,
}

pub(crate) fn is_cursor_kind(k: Kind) -> bool {
    matches!(
        k,
        Kind::Int | Kind::Date | Kind::Timestamp | Kind::TimestampTz
    )
}

/// Parse a stored cursor for a column of kind `k`.
pub(crate) fn parse_cursor(k: Kind, s: &str) -> Result<Value, ConnectorError> {
    let bad = || {
        ConnectorError::Source(format!(
            "the saved position {s:?} does not fit the cursor column"
        ))
    };
    Ok(match k {
        Kind::Int => Value::Int(s.parse().map_err(|_| bad())?),
        Kind::Date => Value::Date(s.parse().map_err(|_| bad())?),
        Kind::Timestamp => Value::Timestamp(
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").map_err(|_| bad())?,
        ),
        Kind::TimestampTz => Value::TimestampTz(
            chrono::DateTime::parse_from_rfc3339(s)
                .map_err(|_| bad())?
                .with_timezone(&chrono::Utc),
        ),
        _ => return Err(bad()),
    })
}

pub(crate) fn cursor_string(v: &Value) -> Option<String> {
    match v {
        Value::Int(x) => Some(x.to_string()),
        Value::Date(x) => Some(x.to_string()),
        Value::Timestamp(x) => Some(x.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()),
        Value::TimestampTz(x) => Some(x.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)),
        _ => None,
    }
}

/// Keeps the greatest cursor value seen.
#[derive(Default)]
pub(crate) struct MaxCursor(Option<Value>);

impl MaxCursor {
    pub fn see(&mut self, v: &Value) {
        let greater = match (&self.0, v) {
            (_, Value::Null) => false,
            (None, _) => true,
            (Some(Value::Int(a)), Value::Int(b)) => b > a,
            (Some(Value::Date(a)), Value::Date(b)) => b > a,
            (Some(Value::Timestamp(a)), Value::Timestamp(b)) => b > a,
            (Some(Value::TimestampTz(a)), Value::TimestampTz(b)) => b > a,
            _ => false,
        };
        if greater {
            self.0 = Some(v.clone());
        }
    }
    pub fn into_string(self) -> Option<String> {
        self.0.as_ref().and_then(cursor_string)
    }
}

/// Quote an identifier: `open` + name (with `close` doubled) + `close`.
pub(crate) fn quote(name: &str, open: char, close: char) -> String {
    let mut s = String::with_capacity(name.len() + 2);
    s.push(open);
    for c in name.chars() {
        if c == close {
            s.push(close);
        }
        s.push(c);
    }
    s.push(close);
    s
}

/// The table's columns, or NotFound; the cursor column (if any) must be one of them.
pub(crate) fn pick<'a>(
    cols: &'a [Col],
    cursor: Option<&Cursor>,
) -> Result<Option<&'a Col>, ConnectorError> {
    if cols.is_empty() {
        return Err(ConnectorError::NotFound(
            "The table was not found, or this connection's user cannot read it.".into(),
        ));
    }
    match cursor {
        None => Ok(None),
        Some(c) => {
            let col = cols.iter().find(|x| x.name == c.column).ok_or_else(|| {
                ConnectorError::NotFound(format!("The table has no column {}.", c.column))
            })?;
            if !is_cursor_kind(col.kind) {
                return Err(ConnectorError::Unsupported(format!(
                    "{} cannot be the cursor of an incremental import: use a whole-number, date or timestamp column.",
                    c.column
                )));
            }
            Ok(Some(col))
        }
    }
}

/// The address to connect to, checked against the policy. With `verify_full`
/// the host name is kept (the certificate must match it); otherwise the checked
/// IP address is used, so a later DNS change cannot redirect the connection.
pub(crate) struct Target {
    pub host: String,
    pub addr: SocketAddr,
}

pub(crate) async fn target(
    src: &Source,
    policy: &safety::Policy,
) -> Result<Target, ConnectorError> {
    let addrs = policy
        .check(&src.host, src.port, src.tls == Tls::Disable)
        .await
        .map_err(ConnectorError::NotAllowed)?;
    let addr = addrs[0];
    let host = if src.tls == Tls::VerifyFull {
        src.host.clone()
    } else {
        addr.ip().to_string()
    };
    Ok(Target { host, addr })
}

/// An `application/x-www-form-urlencoded` body (OAuth token requests).
pub(crate) fn form_body(pairs: &[(&str, &str)]) -> String {
    let e = |s: &str| {
        percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", e(k), e(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// An HTTPS client that connects only to the checked address (by host name,
/// so the certificate is verified unless `tls = require`) and follows no
/// redirects: for sources read through an HTTPS API (TD-063, TD-065).
pub(crate) fn https_client(
    host: &str,
    t: &Target,
    tls: Tls,
    timeout: Duration,
) -> Result<reqwest::Client, ConnectorError> {
    reqwest::Client::builder()
        .resolve(host, t.addr)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .danger_accept_invalid_certs(tls == Tls::Require)
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
        .build()
        .map_err(|e| ConnectorError::Connect(e.to_string()))
}

/// Tables (and views) the connection's user can read, with their columns.
pub async fn list_tables(
    src: &Source,
    policy: &safety::Policy,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    if let Some(a) = &src.agent {
        return a.tables.clone().ok_or_else(|| {
            ConnectorError::Connect(
                "The on-premises agent has not reported this source's tables yet. Check that it is running \
                 and that its configuration has a source with this connection's name."
                    .into(),
            )
        });
    }
    if rdl_db::connections::FILE_KINDS.contains(&src.kind.as_str()) {
        return tokio::time::timeout(
            timeout + Duration::from_secs(15),
            files::list_tables(src, policy),
        )
        .await
        .map_err(|_| ConnectorError::Connect("The storage did not answer in time.".into()))?;
    }
    if src.kind == "iceberg_rest" {
        let c = catalogs(src)?;
        return tokio::time::timeout(
            timeout + Duration::from_secs(15),
            c.list_tables(src, policy, timeout),
        )
        .await
        .map_err(|_| ConnectorError::Connect("The catalog did not answer in time.".into()))?;
    }
    let t = target(src, policy).await?;
    let work = async {
        match src.kind.as_str() {
            "postgres" | "redshift" => postgres::list_tables(src, &t, timeout).await,
            "databricks" => databricks::list_tables(src, &t, timeout).await,
            "bigquery" => bigquery::list_tables(src, &t, policy, timeout).await,
            "snowflake" => snowflake::list_tables(src, &t, timeout).await,
            #[cfg(feature = "mysql")]
            "mysql" => mysql::list_tables(src, &t, timeout).await,
            #[cfg(feature = "sqlserver")]
            "sqlserver" => sqlserver::list_tables(src, &t, timeout).await,
            #[cfg(feature = "oracle")]
            "oracle" => oracle::list_tables(src, &t, timeout).await,
            other => Err(ConnectorError::Unsupported(format!(
                "{other} connections are not available in this build."
            ))),
        }
    };
    tokio::time::timeout(timeout + Duration::from_secs(15), work)
        .await
        .map_err(|_| ConnectorError::Connect("The database did not answer in time.".into()))?
}

/// Export `schema.table` (rows after the cursor, if any) to Parquet at `out`.
pub async fn export(
    src: &Source,
    policy: &safety::Policy,
    schema: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    if src.agent.is_some() {
        return Err(ConnectorError::Unsupported(
            "This source is read by its on-premises agent.".into(),
        ));
    }
    if rdl_db::connections::FILE_KINDS.contains(&src.kind.as_str()) {
        if cursor.is_some() {
            return Err(ConnectorError::Unsupported(
                "Files are imported whole; choose \"the whole table\".".into(),
            ));
        }
        return tokio::time::timeout(
            limits.timeout,
            files::export(src, policy, schema, table, limits, out),
        )
        .await
        .map_err(|_| {
            ConnectorError::Source("The import took longer than this deployment allows.".into())
        })?;
    }
    if src.kind == "iceberg_rest" {
        if cursor.is_some() {
            return Err(ConnectorError::Unsupported(
                "Iceberg tables are imported whole; choose \"the whole table\".".into(),
            ));
        }
        let c = catalogs(src)?;
        return tokio::time::timeout(
            limits.timeout,
            c.export(src, policy, schema, table, limits, out),
        )
        .await
        .map_err(|_| {
            ConnectorError::Source("The import took longer than this deployment allows.".into())
        })?;
    }
    let t = target(src, policy).await?;
    match src.kind.as_str() {
        "postgres" | "redshift" => {
            postgres::export(src, &t, schema, table, cursor, limits, out).await
        }
        "databricks" => {
            databricks::export(src, &t, policy, schema, table, cursor, limits, out).await
        }
        "bigquery" => bigquery::export(src, &t, policy, schema, table, cursor, limits, out).await,
        "snowflake" => snowflake::export(src, &t, schema, table, cursor, limits, out).await,
        #[cfg(feature = "mysql")]
        "mysql" => mysql::export(src, &t, schema, table, cursor, limits, out).await,
        #[cfg(feature = "sqlserver")]
        "sqlserver" => sqlserver::export(src, &t, schema, table, cursor, limits, out).await,
        #[cfg(feature = "oracle")]
        "oracle" => oracle::export(src, &t, schema, table, cursor, limits, out).await,
        other => Err(ConnectorError::Unsupported(format!(
            "{other} connections are not available in this build."
        ))),
    }
}

fn catalogs(src: &Source) -> Result<&Arc<dyn CatalogSource>, ConnectorError> {
    src.catalogs.as_ref().ok_or_else(|| {
        ConnectorError::Unsupported("Iceberg catalogs are not available in this build.".into())
    })
}

/// EN-2.5 reconciliation: the source's row count and non-null count per
/// column, for databases. `None` for catalogs and files (their row counts are
/// what the copy read).
pub async fn source_counts(
    src: &Source,
    policy: &safety::Policy,
    schema: &str,
    table: &str,
    cols: &[String],
    timeout: Duration,
) -> Result<Option<Vec<i64>>, ConnectorError> {
    // Agents report tables, not counts (TD-064).
    if src.agent.is_some()
        || src.kind == "iceberg_rest"
        || rdl_db::connections::FILE_KINDS.contains(&src.kind.as_str())
    {
        return Ok(None);
    }
    let t = target(src, policy).await?;
    let work = async {
        match src.kind.as_str() {
            "postgres" | "redshift" => {
                postgres::counts(src, &t, schema, table, cols, timeout).await
            }
            "databricks" => databricks::counts(src, &t, schema, table, cols, timeout).await,
            "bigquery" => bigquery::counts(src, &t, policy, schema, table, cols, timeout).await,
            "snowflake" => snowflake::counts(src, &t, schema, table, cols, timeout).await,
            #[cfg(feature = "mysql")]
            "mysql" => mysql::counts(src, &t, schema, table, cols, timeout).await,
            #[cfg(feature = "sqlserver")]
            "sqlserver" => sqlserver::counts(src, &t, schema, table, cols).await,
            #[cfg(feature = "oracle")]
            "oracle" => oracle::counts(src, &t, schema, table, cols, timeout).await,
            other => Err(ConnectorError::Unsupported(format!(
                "{other} connections are not available in this build."
            ))),
        }
    };
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| {
            ConnectorError::Source("Counting took longer than this deployment allows.".into())
        })?
        .map(Some)
}

/// EN-2.5 dry run: read the first rows of a table without importing it.
pub async fn probe(
    src: &Source,
    policy: &safety::Policy,
    schema: &str,
    table: &str,
    timeout: Duration,
) -> Result<(), ConnectorError> {
    if src.agent.is_some() {
        // The platform cannot read through an agent; check the reported list instead.
        let tables = list_tables(src, policy, timeout).await?;
        return if tables.iter().any(|t| t.schema == schema && t.name == table) {
            Ok(())
        } else {
            Err(ConnectorError::NotFound(
                "The agent has not reported this table.".into(),
            ))
        };
    }
    let dir = tempfile::tempdir().map_err(|e| ConnectorError::Io(e.to_string()))?;
    let limits = Limits {
        max_rows: 100,
        max_bytes: 16 << 20,
        timeout,
    };
    match export(
        src,
        policy,
        schema,
        table,
        None,
        limits,
        &dir.path().join("probe.parquet"),
    )
    .await
    {
        Ok(_) => Ok(()),
        // More rows than the probe reads: it is readable.
        Err(ConnectorError::TooLarge(m)) if m.contains("rows") => Ok(()),
        Err(e) => Err(e),
    }
}

/// Group (schema, table, column, type) rows into tables, using `kind` to mark cursors.
pub(crate) fn group(
    rows: Vec<(String, String, String, String)>,
    kind: impl Fn(&str) -> Kind,
) -> Vec<SourceTable> {
    let mut out: Vec<SourceTable> = Vec::new();
    for (schema, name, column, ty) in rows {
        let cursor = is_cursor_kind(kind(&ty));
        let col = SourceColumn {
            name: column,
            source_type: ty,
            cursor,
        };
        match out.last_mut() {
            Some(t) if t.schema == schema && t.name == name => t.columns.push(col),
            _ => out.push(SourceTable {
                schema,
                name,
                columns: vec![col],
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_cannot_be_escaped() {
        assert_eq!(quote("students", '"', '"'), "\"students\"");
        assert_eq!(
            quote("a\"; DROP TABLE x; --", '"', '"'),
            "\"a\"\"; DROP TABLE x; --\""
        );
        assert_eq!(quote("we`ird", '`', '`'), "`we``ird`");
        assert_eq!(quote("x]; DROP", '[', ']'), "[x]]; DROP]");
    }

    #[test]
    fn cursors_round_trip_and_track_the_maximum() {
        for (k, s) in [
            (Kind::Int, "42"),
            (Kind::Date, "2026-11-28"),
            (Kind::Timestamp, "2026-11-28T10:11:12.123456"),
            (Kind::TimestampTz, "2026-11-28T10:11:12.123456Z"),
        ] {
            let v = parse_cursor(k, s).unwrap();
            assert_eq!(cursor_string(&v).unwrap(), s);
        }
        assert!(parse_cursor(Kind::Int, "x").is_err());
        assert!(parse_cursor(Kind::Text, "x").is_err());
        let mut m = MaxCursor::default();
        for v in [Value::Int(3), Value::Null, Value::Int(9), Value::Int(4)] {
            m.see(&v);
        }
        assert_eq!(m.into_string().as_deref(), Some("9"));
        assert_eq!(MaxCursor::default().into_string(), None);
    }

    #[test]
    fn cursor_column_must_exist_and_be_ordered() {
        let cols = vec![
            Col {
                name: "id".into(),
                source_type: "bigint".into(),
                kind: Kind::Int,
            },
            Col {
                name: "note".into(),
                source_type: "text".into(),
                kind: Kind::Text,
            },
        ];
        assert!(pick(&cols, None).unwrap().is_none());
        let c = |n: &str| Cursor {
            column: n.into(),
            after: None,
        };
        assert_eq!(pick(&cols, Some(&c("id"))).unwrap().unwrap().name, "id");
        assert!(matches!(
            pick(&cols, Some(&c("note"))),
            Err(ConnectorError::Unsupported(_))
        ));
        assert!(matches!(
            pick(&cols, Some(&c("nope"))),
            Err(ConnectorError::NotFound(_))
        ));
        assert!(matches!(pick(&[], None), Err(ConnectorError::NotFound(_))));
    }

    #[test]
    fn source_debug_hides_the_password() {
        let s = Source {
            kind: "postgres".into(),
            host: "h".into(),
            port: 1,
            database: "d".into(),
            username: "u".into(),
            password: "hunter2".into(),
            tls: Tls::Require,
            path: String::new(),
            oauth_scope: String::new(),
            warehouse: String::new(),
            role_name: String::new(),
            catalogs: None,
            agent: None,
        };
        assert!(!format!("{s:?}").contains("hunter2"));
    }
}
