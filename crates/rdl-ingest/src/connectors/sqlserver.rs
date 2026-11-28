//! Microsoft SQL Server / Azure SQL source (tiberius, pure Rust). The TCP
//! connection goes to the checked address; the host name is kept for the TLS
//! certificate check. Sessions use read-only application intent.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    Col, ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls,
    group, parse_cursor, pick, quote,
};
use futures::TryStreamExt;
use std::path::Path;
use std::time::Duration;
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, ToSql};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

fn kind(t: &str) -> Kind {
    match t {
        "bigint" | "int" | "smallint" | "tinyint" => Kind::Int,
        "bit" => Kind::Bool,
        "float" | "real" => Kind::Float,
        "date" => Kind::Date,
        "datetime" | "datetime2" | "smalldatetime" => Kind::Timestamp,
        "datetimeoffset" => Kind::TimestampTz,
        "binary" | "varbinary" | "image" | "timestamp" | "rowversion" => Kind::Bytes,
        // decimal/money (exact), uniqueidentifier, xml, time, character types…
        _ => Kind::Text,
    }
}

fn select_expr(c: &Col) -> String {
    let q = quote(&c.name, '[', ']');
    match c.kind {
        Kind::Int => format!("CAST({q} AS BIGINT)"),
        Kind::Float => format!("CAST({q} AS FLOAT)"),
        Kind::Timestamp => format!("CAST({q} AS DATETIME2)"),
        Kind::TimestampTz => format!("CAST(SWITCHOFFSET({q}, '+00:00') AS DATETIME2)"),
        Kind::Text
            if matches!(
                c.source_type.as_str(),
                "geography" | "geometry" | "hierarchyid"
            ) =>
        {
            format!("{q}.ToString()")
        }
        Kind::Text => format!("CONVERT(NVARCHAR(MAX), {q})"),
        _ => q,
    }
}

async fn connect(src: &Source, t: &Target) -> Result<Client<Compat<TcpStream>>, ConnectorError> {
    let mut cfg = Config::new();
    cfg.host(&src.host); // for the certificate; the socket goes to the checked address
    cfg.port(t.addr.port());
    cfg.database(&src.database);
    cfg.application_name("rdl-import");
    cfg.authentication(AuthMethod::sql_server(&src.username, &src.password));
    cfg.readonly(true);
    match src.tls {
        Tls::VerifyFull => cfg.encryption(EncryptionLevel::Required),
        Tls::Require => {
            cfg.encryption(EncryptionLevel::Required);
            cfg.trust_cert();
        }
        Tls::Disable => cfg.encryption(EncryptionLevel::NotSupported),
    }
    let tcp = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(t.addr))
        .await
        .map_err(|_| ConnectorError::Connect("The database did not answer in time.".into()))?
        .map_err(|e| ConnectorError::Connect(format!("Could not connect: {e}")))?;
    tcp.set_nodelay(true).ok();
    tokio::time::timeout(
        Duration::from_secs(15),
        Client::connect(cfg, tcp.compat_write()),
    )
    .await
    .map_err(|_| ConnectorError::Connect("The database did not answer in time.".into()))?
    .map_err(|e| ConnectorError::Connect(format!("Could not connect: {e}")))
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    _timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let mut client = connect(src, t).await?;
    let rows = client
        .simple_query(
            "SELECT TOP 50000 TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, DATA_TYPE FROM INFORMATION_SCHEMA.COLUMNS
              ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
        )
        .await
        .map_err(|e| ConnectorError::Source(format!("Could not list tables: {e}")))?
        .into_first_result()
        .await
        .map_err(|e| ConnectorError::Source(format!("Could not list tables: {e}")))?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let s = |i: usize| r.get::<&str, _>(i).unwrap_or_default().to_string();
        out.push((s(0), s(1), s(2), s(3)));
    }
    Ok(group(out, kind))
}

pub(super) async fn export(
    src: &Source,
    t: &Target,
    schema: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    let work = async {
        let mut client = connect(src, t).await?;
        let rows = client
            .query(
                "SELECT COLUMN_NAME, DATA_TYPE FROM INFORMATION_SCHEMA.COLUMNS
                  WHERE TABLE_SCHEMA = @P1 AND TABLE_NAME = @P2 ORDER BY ORDINAL_POSITION",
                &[&schema, &table],
            )
            .await
            .map_err(|e| {
                ConnectorError::Source(format!("Could not read the table's columns: {e}"))
            })?
            .into_first_result()
            .await
            .map_err(|e| {
                ConnectorError::Source(format!("Could not read the table's columns: {e}"))
            })?;
        let cols: Vec<Col> = rows
            .iter()
            .map(|r| {
                let name = r.get::<&str, _>(0).unwrap_or_default().to_string();
                let ty = r.get::<&str, _>(1).unwrap_or_default().to_string();
                Col {
                    kind: kind(&ty),
                    name,
                    source_type: ty,
                }
            })
            .collect();
        let cursor_col = pick(&cols, cursor)?;
        let list = cols.iter().map(select_expr).collect::<Vec<_>>().join(", ");
        let from = format!("{}.{}", quote(schema, '[', ']'), quote(table, '[', ']'));
        let after = match (cursor_col, cursor.and_then(|c| c.after.as_deref())) {
            (Some(c), Some(a)) => Some((c, parse_cursor(c.kind, a)?)),
            _ => None,
        };
        let sql = match (&after, cursor_col) {
            (Some((c, _)), _) => {
                let e = select_expr(c);
                format!("SELECT {list} FROM {from} WHERE {e} > @P1 ORDER BY {e}")
            }
            (None, Some(c)) => format!("SELECT {list} FROM {from} ORDER BY {}", select_expr(c)),
            (None, None) => format!("SELECT {list} FROM {from}"),
        };
        let p_int;
        let p_date;
        let p_ts;
        let params: Vec<&dyn ToSql> = match &after {
            Some((_, Value::Int(x))) => {
                p_int = *x;
                vec![&p_int]
            }
            Some((_, Value::Date(x))) => {
                p_date = *x;
                vec![&p_date]
            }
            Some((_, Value::Timestamp(x))) => {
                p_ts = *x;
                vec![&p_ts]
            }
            Some((_, Value::TimestampTz(x))) => {
                p_ts = x.naive_utc();
                vec![&p_ts]
            }
            _ => vec![],
        };
        let mut sink = Sink::create(
            out,
            cols.iter()
                .map(|c| Column {
                    name: c.name.clone(),
                    kind: c.kind,
                })
                .collect(),
            limits.max_rows,
            limits.max_bytes,
        )?;
        let cursor_idx = cursor_col.and_then(|c| cols.iter().position(|x| x.name == c.name));
        let mut max = MaxCursor::default();
        let mut stream = client
            .query(sql, &params)
            .await
            .map_err(|e| ConnectorError::Source(format!("Reading the table failed: {e}")))?
            .into_row_stream();
        while let Some(r) = stream
            .try_next()
            .await
            .map_err(|e| ConnectorError::Source(format!("Reading the table failed: {e}")))?
        {
            let mut vals = Vec::with_capacity(cols.len());
            for (i, c) in cols.iter().enumerate() {
                let get = |e: tiberius::error::Error| {
                    ConnectorError::Source(format!("column {}: {e}", c.name))
                };
                vals.push(match c.kind {
                    Kind::Int => r
                        .try_get::<i64, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Int),
                    Kind::Float => r
                        .try_get::<f64, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Float),
                    Kind::Bool => r
                        .try_get::<bool, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Bool),
                    Kind::Text => r
                        .try_get::<&str, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, |s| Value::Text(s.to_string())),
                    Kind::Date => r
                        .try_get::<chrono::NaiveDate, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Date),
                    Kind::Timestamp => r
                        .try_get::<chrono::NaiveDateTime, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Timestamp),
                    Kind::TimestampTz => r
                        .try_get::<chrono::NaiveDateTime, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, |d| Value::TimestampTz(d.and_utc())),
                    Kind::Bytes => r
                        .try_get::<&[u8], _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, |b| Value::Bytes(b.to_vec())),
                });
            }
            if let Some(i) = cursor_idx {
                max.see(&vals[i]);
            }
            sink.push_row(vals)?;
        }
        let rows = sink.finish()?;
        Ok(Exported {
            rows,
            max_cursor: max.into_string(),
        })
    };
    tokio::time::timeout(limits.timeout, work)
        .await
        .map_err(|_| {
            ConnectorError::Source(
                "Reading the table took longer than this deployment allows.".into(),
            )
        })?
}

/// EN-2.5: `COUNT_BIG(*)` and `COUNT_BIG(column)` for each column, in one query.
pub(super) async fn counts(
    src: &Source,
    t: &Target,
    schema: &str,
    table: &str,
    cols: &[String],
) -> Result<Vec<i64>, ConnectorError> {
    let mut client = connect(src, t).await?;
    let list = std::iter::once("COUNT_BIG(*)".to_string())
        .chain(
            cols.iter()
                .map(|c| format!("COUNT_BIG({})", quote(c, '[', ']'))),
        )
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {list} FROM {}.{}",
        quote(schema, '[', ']'),
        quote(table, '[', ']')
    );
    let row = client
        .simple_query(sql)
        .await
        .map_err(|e| ConnectorError::Source(format!("Could not count rows: {e}")))?
        .into_row()
        .await
        .map_err(|e| ConnectorError::Source(format!("Could not count rows: {e}")))?
        .ok_or_else(|| ConnectorError::Source("No result".into()))?;
    (0..=cols.len())
        .map(|i| {
            row.get::<i64, _>(i)
                .ok_or_else(|| ConnectorError::Source("Missing count".into()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_types_and_expressions() {
        assert_eq!(kind("int"), Kind::Int);
        assert_eq!(kind("decimal"), Kind::Text);
        assert_eq!(kind("datetimeoffset"), Kind::TimestampTz);
        assert_eq!(kind("uniqueidentifier"), Kind::Text);
        let c = |n: &str, t: &str| Col {
            name: n.into(),
            source_type: t.into(),
            kind: kind(t),
        };
        assert_eq!(select_expr(&c("a]b", "int")), "CAST([a]]b] AS BIGINT)");
        assert_eq!(select_expr(&c("g", "geography")), "[g].ToString()");
        assert_eq!(
            select_expr(&c("t", "datetimeoffset")),
            "CAST(SWITCHOFFSET([t], '+00:00') AS DATETIME2)"
        );
    }
}
