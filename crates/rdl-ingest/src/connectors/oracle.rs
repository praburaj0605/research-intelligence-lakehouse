//! Oracle Database source (EN-1.4, TD-064), built into the on-premises agent
//! only (`oracle` feature): the `oracle` crate loads Oracle Instant Client at
//! run time, which the agent's host provides. `database` is the service name.
//! Sessions are read-only, with a per-call timeout. The driver is blocking, so
//! each operation runs on a blocking thread.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    Col, ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls,
    group, parse_cursor, pick, quote,
};
use chrono::{NaiveDateTime, Utc};
use oracle::Connection;
use oracle::sql_type::ToSql;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `source_type` is Oracle's data type, with whole-number NUMBERs written as
/// `NUMBER(p,0)` by the listing query.
fn kind(t: &str) -> Kind {
    if t.starts_with("NUMBER(") && t.ends_with(",0)") {
        return Kind::Int;
    }
    if t.starts_with("TIMESTAMP") && t.contains("TIME ZONE") {
        return Kind::TimestampTz;
    }
    match t {
        "BINARY_FLOAT" | "BINARY_DOUBLE" | "FLOAT" => Kind::Float,
        // An Oracle DATE has a time of day.
        "DATE" => Kind::Timestamp,
        "RAW" | "LONG RAW" | "BLOB" => Kind::Bytes,
        "BOOLEAN" => Kind::Bool,
        _ if t.starts_with("TIMESTAMP") => Kind::Timestamp,
        // NUMBER with a fraction (exact), character types, CLOB, intervals…
        _ => Kind::Text,
    }
}

fn select_expr(c: &Col) -> String {
    let q = quote(&c.name, '"', '"');
    match c.kind {
        Kind::TimestampTz => format!("SYS_EXTRACT_UTC({q})"),
        Kind::Timestamp => format!("CAST({q} AS TIMESTAMP)"),
        Kind::Text if c.source_type == "NUMBER" => format!("TO_CHAR({q}, 'TM9')"),
        _ => q,
    }
}

const LIST: &str = "SELECT owner, table_name, column_name,
        CASE WHEN data_type = 'NUMBER' AND data_scale = 0 AND data_precision <= 18
             THEN 'NUMBER(' || data_precision || ',0)' ELSE data_type END
   FROM all_tab_columns
  WHERE owner IN (SELECT username FROM all_users WHERE oracle_maintained = 'N')
  ORDER BY owner, table_name, column_id
  FETCH FIRST 50000 ROWS ONLY";

fn connect_string(src: &Source, t: &Target) -> String {
    let service = &src.database;
    match src.tls {
        Tls::Disable => format!("//{}:{}/{service}", t.host, t.addr.port()),
        Tls::VerifyFull => format!(
            "tcps://{}:{}/{service}?ssl_server_dn_match=true",
            t.host,
            t.addr.port()
        ),
        Tls::Require => format!(
            "tcps://{}:{}/{service}?ssl_server_dn_match=false",
            t.host,
            t.addr.port()
        ),
    }
}

fn connect(src: &Source, t: &Target, timeout: Duration) -> Result<Connection, ConnectorError> {
    let conn = Connection::connect(&src.username, &src.password, connect_string(src, t))
        .map_err(|e| ConnectorError::Connect(format!("Could not connect: {e}")))?;
    conn.set_call_timeout(Some(timeout))
        .map_err(|e| ConnectorError::Connect(format!("Could not set a timeout: {e}")))?;
    conn.execute("SET TRANSACTION READ ONLY", &[])
        .map_err(|e| {
            ConnectorError::Connect(format!("Could not set up a read-only session: {e}"))
        })?;
    Ok(conn)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ConnectorError> + Send + 'static,
) -> Result<T, ConnectorError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ConnectorError::Io(format!("the Oracle reader stopped: {e}")))?
}

fn src_err(what: &'static str) -> impl Fn(oracle::Error) -> ConnectorError {
    move |e| ConnectorError::Source(format!("{what}: {e}"))
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let (src, t) = (
        src.clone(),
        Target {
            host: t.host.clone(),
            addr: t.addr,
        },
    );
    blocking(move || {
        let conn = connect(&src, &t, timeout)?;
        let err = src_err("Could not list tables");
        let mut out = Vec::new();
        for r in conn.query(LIST, &[]).map_err(&err)? {
            let r = r.map_err(&err)?;
            out.push((
                r.get(0).map_err(&err)?,
                r.get(1).map_err(&err)?,
                r.get(2).map_err(&err)?,
                r.get(3).map_err(&err)?,
            ));
        }
        let _ = conn.close();
        Ok(group(out, kind))
    })
    .await
}

fn columns(conn: &Connection, schema: &str, table: &str) -> Result<Vec<Col>, ConnectorError> {
    let err = src_err("Could not read the table's columns");
    let sql = "SELECT column_name,
                      CASE WHEN data_type = 'NUMBER' AND data_scale = 0 AND data_precision <= 18
                           THEN 'NUMBER(' || data_precision || ',0)' ELSE data_type END
                 FROM all_tab_columns WHERE owner = :1 AND table_name = :2 ORDER BY column_id";
    let mut cols = Vec::new();
    for r in conn.query(sql, &[&schema, &table]).map_err(&err)? {
        let r = r.map_err(&err)?;
        let (name, ty): (String, String) = (r.get(0).map_err(&err)?, r.get(1).map_err(&err)?);
        cols.push(Col {
            kind: kind(&ty),
            name,
            source_type: ty,
        });
    }
    Ok(cols)
}

/// The cursor bound as Oracle compares it: a whole number, or a timestamp (UTC for time-zone columns).
fn cursor_param(v: &Value) -> Option<Box<dyn ToSql + Send>> {
    Some(match v {
        Value::Int(x) => Box::new(*x),
        Value::Timestamp(x) => Box::new(*x),
        Value::TimestampTz(x) => Box::new(x.naive_utc()),
        Value::Date(x) => Box::new(x.and_hms_opt(0, 0, 0)?),
        _ => return None,
    })
}

fn read(r: &oracle::Row, i: usize, c: &Col) -> Result<Value, ConnectorError> {
    let get = |e: oracle::Error| ConnectorError::Source(format!("column {}: {e}", c.name));
    Ok(match c.kind {
        Kind::Int => r
            .get::<_, Option<i64>>(i)
            .map_err(get)?
            .map_or(Value::Null, Value::Int),
        Kind::Float => r
            .get::<_, Option<f64>>(i)
            .map_err(get)?
            .map_or(Value::Null, Value::Float),
        Kind::Bool => r
            .get::<_, Option<bool>>(i)
            .map_err(get)?
            .map_or(Value::Null, Value::Bool),
        Kind::Text => r
            .get::<_, Option<String>>(i)
            .map_err(get)?
            .map_or(Value::Null, Value::Text),
        Kind::Date => r
            .get::<_, Option<NaiveDateTime>>(i)
            .map_err(get)?
            .map_or(Value::Null, |d| Value::Date(d.date())),
        Kind::Timestamp => r
            .get::<_, Option<NaiveDateTime>>(i)
            .map_err(get)?
            .map_or(Value::Null, Value::Timestamp),
        Kind::TimestampTz => r
            .get::<_, Option<NaiveDateTime>>(i)
            .map_err(get)?
            .map_or(Value::Null, |d| {
                Value::TimestampTz(d.and_utc().with_timezone(&Utc))
            }),
        Kind::Bytes => r
            .get::<_, Option<Vec<u8>>>(i)
            .map_err(get)?
            .map_or(Value::Null, Value::Bytes),
    })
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
    let (src, t) = (
        src.clone(),
        Target {
            host: t.host.clone(),
            addr: t.addr,
        },
    );
    let (schema, table, cursor, out): (String, String, Option<Cursor>, PathBuf) =
        (schema.into(), table.into(), cursor.cloned(), out.into());
    blocking(move || {
        let conn = connect(&src, &t, limits.timeout)?;
        let cols = columns(&conn, &schema, &table)?;
        let cursor_col = pick(&cols, cursor.as_ref())?;
        let list = cols.iter().map(select_expr).collect::<Vec<_>>().join(", ");
        let from = format!("{}.{}", quote(&schema, '"', '"'), quote(&table, '"', '"'));
        let after = match (cursor_col, cursor.as_ref().and_then(|c| c.after.as_deref())) {
            (Some(c), Some(a)) => Some(parse_cursor(c.kind, a)?),
            _ => None,
        };
        let key = cursor_col.map(select_expr);
        let sql = match (&after, &key) {
            (Some(_), Some(k)) => format!("SELECT {list} FROM {from} WHERE {k} > :1 ORDER BY {k}"),
            (None, Some(k)) => format!("SELECT {list} FROM {from} ORDER BY {k}"),
            _ => format!("SELECT {list} FROM {from}"),
        };
        let param = after
            .as_ref()
            .map(|v| {
                cursor_param(v).ok_or_else(|| ConnectorError::Source("unsupported cursor".into()))
            })
            .transpose()?;
        let params: Vec<&dyn ToSql> = param.iter().map(|p| p.as_ref() as &dyn ToSql).collect();
        let mut sink = Sink::create(
            &out,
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
        let err = src_err("Reading the table failed");
        for r in conn.query(&sql, &params).map_err(&err)? {
            let r = r.map_err(&err)?;
            let vals = cols
                .iter()
                .enumerate()
                .map(|(i, c)| read(&r, i, c))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(i) = cursor_idx {
                max.see(&vals[i]);
            }
            sink.push_row(vals)?;
        }
        let _ = conn.close();
        let rows = sink.finish()?;
        Ok(Exported {
            rows,
            max_cursor: max.into_string(),
        })
    })
    .await
}

/// EN-2.5: `COUNT(*)` and `COUNT(column)` for each column, in one query.
pub(super) async fn counts(
    src: &Source,
    t: &Target,
    schema: &str,
    table: &str,
    cols: &[String],
    timeout: Duration,
) -> Result<Vec<i64>, ConnectorError> {
    let list = std::iter::once("COUNT(*)".to_string())
        .chain(
            cols.iter()
                .map(|c| format!("COUNT({})", quote(c, '"', '"'))),
        )
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {list} FROM {}.{}",
        quote(schema, '"', '"'),
        quote(table, '"', '"')
    );
    let (src, t, n) = (
        src.clone(),
        Target {
            host: t.host.clone(),
            addr: t.addr,
        },
        cols.len(),
    );
    blocking(move || {
        let conn = connect(&src, &t, timeout)?;
        let err = src_err("Could not count rows");
        let row = conn.query_row(&sql, &[]).map_err(&err)?;
        (0..=n)
            .map(|i| row.get::<_, i64>(i).map_err(&err))
            .collect()
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_map_to_export_kinds() {
        assert_eq!(kind("NUMBER(10,0)"), Kind::Int);
        assert_eq!(
            kind("NUMBER"),
            Kind::Text,
            "a NUMBER without a scale keeps its digits as text"
        );
        assert_eq!(kind("DATE"), Kind::Timestamp);
        assert_eq!(kind("TIMESTAMP(6)"), Kind::Timestamp);
        assert_eq!(kind("TIMESTAMP(6) WITH TIME ZONE"), Kind::TimestampTz);
        assert_eq!(kind("TIMESTAMP(6) WITH LOCAL TIME ZONE"), Kind::TimestampTz);
        assert_eq!(kind("BINARY_DOUBLE"), Kind::Float);
        assert_eq!(kind("BLOB"), Kind::Bytes);
        assert_eq!(kind("VARCHAR2"), Kind::Text);
        let tz = Col {
            name: "seen".into(),
            source_type: "TIMESTAMP(6) WITH TIME ZONE".into(),
            kind: Kind::TimestampTz,
        };
        assert_eq!(select_expr(&tz), "SYS_EXTRACT_UTC(\"seen\")");
        let n = Col {
            name: "a\"b".into(),
            source_type: "NUMBER".into(),
            kind: Kind::Text,
        };
        assert_eq!(select_expr(&n), "TO_CHAR(\"a\"\"b\", 'TM9')");
    }

    #[test]
    fn connect_strings_follow_the_tls_mode() {
        let mut src = Source {
            kind: "oracle".into(),
            host: "db.example.org".into(),
            port: 2484,
            database: "ORCLPDB1".into(),
            username: "u".into(),
            password: "p".into(),
            tls: Tls::VerifyFull,
            path: String::new(),
            oauth_scope: String::new(),
            warehouse: String::new(),
            role_name: String::new(),
            catalogs: None,
            agent: None,
        };
        let t = Target {
            host: "db.example.org".into(),
            addr: "10.0.0.5:2484".parse().unwrap(),
        };
        assert_eq!(
            connect_string(&src, &t),
            "tcps://db.example.org:2484/ORCLPDB1?ssl_server_dn_match=true"
        );
        src.tls = Tls::Disable;
        let t = Target {
            host: "10.0.0.5".into(),
            addr: "10.0.0.5:1521".parse().unwrap(),
        };
        assert_eq!(connect_string(&src, &t), "//10.0.0.5:1521/ORCLPDB1");
    }
}
