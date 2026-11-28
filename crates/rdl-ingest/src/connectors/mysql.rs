//! MySQL and MariaDB source (sqlx). Read-only session, UTC, statement timeout.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    Col, ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls,
    group, parse_cursor, pick, quote,
};
use futures::TryStreamExt;
use sqlx::mysql::{MySqlConnectOptions, MySqlSslMode};
use sqlx::{AssertSqlSafe, Connection, Executor, MySqlConnection, Row};
use std::path::Path;
use std::time::Duration;

/// `column_type` is the full type (e.g. `bigint unsigned`); `data_type` the base.
fn kind_of(data_type: &str, column_type: &str) -> Kind {
    let unsigned = column_type.contains("unsigned");
    match data_type {
        "bigint" if unsigned => Kind::Text, // may exceed i64
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" | "bigint" | "year" => Kind::Int,
        "float" | "double" | "real" => Kind::Float,
        "date" => Kind::Date,
        "datetime" => Kind::Timestamp,
        "timestamp" => Kind::TimestampTz,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => Kind::Bytes,
        // decimal (exact), char/text, enum/set, json, time, bit…
        _ => Kind::Text,
    }
}

/// For listing, where only one type string is carried: `data_type|column_type`.
fn kind(t: &str) -> Kind {
    let (d, c) = t.split_once('|').unwrap_or((t, t));
    kind_of(d, c)
}

fn select_expr(c: &Col) -> String {
    let q = quote(&c.name, '`', '`');
    match c.kind {
        Kind::Int => format!("CAST({q} AS SIGNED)"),
        Kind::Float => format!("({q} + 0e0)"),
        Kind::Text => format!("CAST({q} AS CHAR)"),
        _ => q,
    }
}

async fn connect(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<MySqlConnection, ConnectorError> {
    let opts = MySqlConnectOptions::new()
        .host(&t.host)
        .port(t.addr.port())
        .username(&src.username)
        .password(&src.password)
        .database(&src.database)
        .statement_cache_capacity(0)
        .timezone(Some("+00:00".into()))
        .ssl_mode(match src.tls {
            Tls::VerifyFull => MySqlSslMode::VerifyIdentity,
            Tls::Require => MySqlSslMode::Required,
            Tls::Disable => MySqlSslMode::Disabled,
        });
    let mut conn = tokio::time::timeout(
        Duration::from_secs(15),
        MySqlConnection::connect_with(&opts),
    )
    .await
    .map_err(|_| ConnectorError::Connect("The database did not answer in time.".into()))?
    .map_err(|e| ConnectorError::Connect(format!("Could not connect: {e}")))?;
    conn.execute("SET SESSION TRANSACTION READ ONLY")
        .await
        .map_err(|e| {
            ConnectorError::Connect(format!("Could not set up a read-only session: {e}"))
        })?;
    // MySQL and MariaDB name the statement timeout differently; set whichever exists.
    let ms = timeout.as_millis().min(u32::MAX as u128);
    let _ = conn
        .execute(AssertSqlSafe(format!(
            "SET SESSION max_execution_time = {ms}"
        )))
        .await;
    let _ = conn
        .execute(AssertSqlSafe(format!(
            "SET SESSION max_statement_time = {}",
            ms / 1000
        )))
        .await;
    Ok(conn)
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let mut conn = connect(src, t, timeout).await?;
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT CAST(table_schema AS CHAR), CAST(table_name AS CHAR), CAST(column_name AS CHAR),
                CONCAT(CAST(data_type AS CHAR), '|', CAST(column_type AS CHAR))
           FROM information_schema.columns
          WHERE table_schema = DATABASE()
          ORDER BY table_schema, table_name, ordinal_position LIMIT 50000",
    )
    .fetch_all(&mut conn)
    .await
    .map_err(|e| ConnectorError::Source(format!("Could not list tables: {e}")))?;
    let _ = conn.close().await;
    // Show the plain type name; keep `unsigned` visible.
    let mut tables = group(rows, kind);
    for tb in &mut tables {
        for c in &mut tb.columns {
            c.source_type = c
                .source_type
                .split_once('|')
                .map_or(c.source_type.clone(), |(_, full)| full.to_string());
        }
    }
    Ok(tables)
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
    let mut conn = connect(src, t, limits.timeout).await?;
    let cols: Vec<Col> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT CAST(column_name AS CHAR), CAST(data_type AS CHAR), CAST(column_type AS CHAR)
           FROM information_schema.columns WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut conn)
    .await
    .map_err(|e| ConnectorError::Source(format!("Could not read the table's columns: {e}")))?
    .into_iter()
    .map(|(name, d, c)| Col { kind: kind_of(&d, &c), name, source_type: c })
    .collect();
    let cursor_col = pick(&cols, cursor)?;
    let list = cols.iter().map(select_expr).collect::<Vec<_>>().join(", ");
    let from = format!("{}.{}", quote(schema, '`', '`'), quote(table, '`', '`'));
    let after = match (cursor_col, cursor.and_then(|c| c.after.as_deref())) {
        (Some(c), Some(a)) => Some((c, parse_cursor(c.kind, a)?)),
        _ => None,
    };
    let sql = match (&after, cursor_col) {
        (Some((c, _)), _) => {
            let q = quote(&c.name, '`', '`');
            format!("SELECT {list} FROM {from} WHERE {q} > ? ORDER BY {q}")
        }
        (None, Some(c)) => format!(
            "SELECT {list} FROM {from} ORDER BY {}",
            quote(&c.name, '`', '`')
        ),
        (None, None) => format!("SELECT {list} FROM {from}"),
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
    {
        let mut q = sqlx::query(AssertSqlSafe(sql));
        if let Some((_, v)) = &after {
            q = match v {
                Value::Int(x) => q.bind(*x),
                Value::Date(x) => q.bind(*x),
                Value::Timestamp(x) => q.bind(*x),
                Value::TimestampTz(x) => q.bind(*x),
                _ => q,
            };
        }
        let mut rows = q.fetch(&mut conn);
        while let Some(r) = rows
            .try_next()
            .await
            .map_err(|e| ConnectorError::Source(format!("Reading the table failed: {e}")))?
        {
            let mut vals = Vec::with_capacity(cols.len());
            for (i, c) in cols.iter().enumerate() {
                let get =
                    |e: sqlx::Error| ConnectorError::Source(format!("column {}: {e}", c.name));
                vals.push(match c.kind {
                    Kind::Int => r
                        .try_get::<Option<i64>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Int),
                    Kind::Float => r
                        .try_get::<Option<f64>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Float),
                    Kind::Bool => r
                        .try_get::<Option<bool>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Bool),
                    Kind::Text => r
                        .try_get::<Option<String>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Text),
                    Kind::Date => r
                        .try_get::<Option<chrono::NaiveDate>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Date),
                    Kind::Timestamp => r
                        .try_get::<Option<chrono::NaiveDateTime>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Timestamp),
                    Kind::TimestampTz => r
                        .try_get::<Option<chrono::DateTime<chrono::Utc>>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::TimestampTz),
                    Kind::Bytes => r
                        .try_get::<Option<Vec<u8>>, _>(i)
                        .map_err(get)?
                        .map_or(Value::Null, Value::Bytes),
                });
            }
            if let Some(i) = cursor_idx {
                max.see(&vals[i]);
            }
            sink.push_row(vals)?;
        }
    }
    let _ = conn.close().await;
    let rows = sink.finish()?;
    Ok(Exported {
        rows,
        max_cursor: max.into_string(),
    })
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
    let mut conn = connect(src, t, timeout).await?;
    let list = std::iter::once("COUNT(*)".to_string())
        .chain(
            cols.iter()
                .map(|c| format!("COUNT({})", quote(c, '`', '`'))),
        )
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {list} FROM {}.{}",
        quote(schema, '`', '`'),
        quote(table, '`', '`')
    );
    let row = sqlx::query(AssertSqlSafe(sql))
        .fetch_one(&mut conn)
        .await
        .map_err(|e| ConnectorError::Source(format!("Could not count rows: {e}")))?;
    (0..=cols.len())
        .map(|i| {
            row.try_get::<i64, _>(i)
                .map_err(|e| ConnectorError::Source(e.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_types() {
        assert_eq!(kind_of("int", "int(11)"), Kind::Int);
        assert_eq!(kind_of("bigint", "bigint unsigned"), Kind::Text);
        assert_eq!(kind_of("int", "int unsigned"), Kind::Int);
        assert_eq!(kind_of("decimal", "decimal(10,2)"), Kind::Text);
        assert_eq!(kind_of("timestamp", "timestamp"), Kind::TimestampTz);
        assert_eq!(kind_of("datetime", "datetime(6)"), Kind::Timestamp);
        assert_eq!(kind_of("longblob", "longblob"), Kind::Bytes);
        assert_eq!(kind_of("json", "json"), Kind::Text);
        assert_eq!(kind("bigint|bigint unsigned"), Kind::Text);
    }
}
