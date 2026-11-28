//! PostgreSQL source (sqlx). Read-only session with a statement timeout.
//! Amazon Redshift speaks the same protocol (EN-2.4, TD-065): the same reader,
//! with a read-only transaction and its own types written as text.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    Col, ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls,
    group, parse_cursor, pick, quote,
};
use futures::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection, Row};
use std::path::Path;
use std::time::Duration;

fn kind(data_type: &str) -> Kind {
    match data_type {
        "smallint" | "integer" | "bigint" => Kind::Int,
        "real" | "double precision" => Kind::Float,
        "boolean" => Kind::Bool,
        "date" => Kind::Date,
        "timestamp without time zone" => Kind::Timestamp,
        "timestamp with time zone" => Kind::TimestampTz,
        "bytea" => Kind::Bytes,
        // numeric (exact), uuid, json, text, enums, arrays, times, intervals…
        _ => Kind::Text,
    }
}

fn select_expr(c: &Col, redshift: bool) -> String {
    let q = quote(&c.name, '"', '"');
    if redshift && c.kind == Kind::Text {
        match c.source_type.as_str() {
            "super" => return format!("JSON_SERIALIZE({q})"),
            "geometry" | "geography" => return format!("ST_AsEWKT({q})"),
            "varbyte" | "binary varying" => return format!("TO_HEX({q})"),
            _ => {}
        }
    }
    match c.kind {
        Kind::Int => format!("{q}::int8"),
        Kind::Float => format!("{q}::float8"),
        Kind::Text => format!("{q}::text"),
        _ => q,
    }
}

async fn connect(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<PgConnection, ConnectorError> {
    let opts = PgConnectOptions::new()
        .host(&t.host)
        .port(t.addr.port())
        .username(&src.username)
        .password(&src.password)
        .database(&src.database)
        .application_name("rdl-import")
        .statement_cache_capacity(0)
        .ssl_mode(match src.tls {
            Tls::VerifyFull => PgSslMode::VerifyFull,
            Tls::Require => PgSslMode::Require,
            Tls::Disable => PgSslMode::Disable,
        });
    let mut conn = tokio::time::timeout(Duration::from_secs(15), PgConnection::connect_with(&opts))
        .await
        .map_err(|_| ConnectorError::Connect("The database did not answer in time.".into()))?
        .map_err(|e| ConnectorError::Connect(format!("Could not connect: {e}")))?;
    let ms = timeout.as_millis().min(i32::MAX as u128);
    let setup = if src.kind == "redshift" {
        // Redshift: one read-only transaction for the session's queries.
        format!("BEGIN READ ONLY; SET statement_timeout TO {ms}")
    } else {
        format!(
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY; SET statement_timeout = {ms}"
        )
    };
    conn.execute(AssertSqlSafe(setup)).await.map_err(|e| {
        ConnectorError::Connect(format!("Could not set up a read-only session: {e}"))
    })?;
    Ok(conn)
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let mut conn = connect(src, t, timeout).await?;
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(concat!(
        "SELECT table_schema::text, table_name::text, column_name::text, data_type::text
           FROM information_schema.columns
          WHERE table_schema NOT IN ('pg_catalog', 'information_schema', 'pg_internal', 'pg_automv', 'catalog_history')
            AND table_schema NOT LIKE 'pg\\_toast%'",
        " ORDER BY 1, 2, ordinal_position LIMIT 50000"
    ))
    .fetch_all(&mut conn)
    .await
    .map_err(|e| ConnectorError::Source(format!("Could not list tables: {e}")))?;
    let _ = conn.close().await;
    Ok(group(rows, kind))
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
    let cols: Vec<Col> = sqlx::query_as::<_, (String, String)>(
        "SELECT column_name::text, data_type::text FROM information_schema.columns
          WHERE table_schema = $1 AND table_name = $2 ORDER BY ordinal_position",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(&mut conn)
    .await
    .map_err(|e| ConnectorError::Source(format!("Could not read the table's columns: {e}")))?
    .into_iter()
    .map(|(name, ty)| Col {
        kind: kind(&ty),
        name,
        source_type: ty,
    })
    .collect();
    let cursor_col = pick(&cols, cursor)?;
    let list = cols
        .iter()
        .map(|c| select_expr(c, src.kind == "redshift"))
        .collect::<Vec<_>>()
        .join(", ");
    let from = format!("{}.{}", quote(schema, '"', '"'), quote(table, '"', '"'));
    let after = match (cursor_col, cursor.and_then(|c| c.after.as_deref())) {
        (Some(c), Some(a)) => Some((c, parse_cursor(c.kind, a)?)),
        _ => None,
    };
    let sql = match (&after, cursor_col) {
        (Some((c, _)), _) => {
            let q = quote(&c.name, '"', '"');
            format!("SELECT {list} FROM {from} WHERE {q} > $1 ORDER BY {q}")
        }
        (None, Some(c)) => format!(
            "SELECT {list} FROM {from} ORDER BY {}",
            quote(&c.name, '"', '"')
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
                .map(|c| format!("COUNT({})", quote(c, '"', '"'))),
        )
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {list} FROM {}.{}",
        quote(schema, '"', '"'),
        quote(table, '"', '"')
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
    fn redshift_types_are_written_as_text() {
        let col = |name: &str, ty: &str| Col {
            name: name.into(),
            source_type: ty.into(),
            kind: kind(ty),
        };
        assert_eq!(
            select_expr(&col("doc", "super"), true),
            "JSON_SERIALIZE(\"doc\")"
        );
        assert_eq!(
            select_expr(&col("site", "geometry"), true),
            "ST_AsEWKT(\"site\")"
        );
        assert_eq!(select_expr(&col("raw", "varbyte"), true), "TO_HEX(\"raw\")");
        assert_eq!(
            select_expr(&col("doc", "super"), false),
            "\"doc\"::text",
            "PostgreSQL is unchanged"
        );
        assert_eq!(select_expr(&col("n", "integer"), true), "\"n\"::int8");
    }
}
