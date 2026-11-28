//! Databricks through the SQL Statement Execution API (EN-2.4, TD-065): HTTPS
//! and JSON, no driver. `database` is the Unity Catalog catalog, `warehouse`
//! the SQL warehouse id. Sign-in with a personal access token, or OAuth with a
//! service principal (client id as the user, secret as the password).
//!
//! Listing and counts come back inline. Exports use external links (inline
//! results stop at 25 MiB): each chunk is a JSON file on the workspace's cloud
//! storage, fetched without the Databricks token from an address the
//! connector policy checks.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls, group,
    https_client, parse_cursor, pick, safety,
};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde_json::{Value as Json, json};
use std::path::Path;
use std::time::Duration;

fn src_err(m: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::Source(m.to_string())
}

/// Spark SQL identifiers: backticks, with a backtick written twice.
fn q(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// A Databricks type (manifest `type_name` or INFORMATION_SCHEMA `data_type`) → export kind.
pub(super) fn kind(ty: &str) -> Kind {
    let base = ty.split(['(', '<']).next().unwrap_or(ty).trim();
    match base.to_ascii_uppercase().as_str() {
        "TINYINT" | "BYTE" | "SMALLINT" | "SHORT" | "INT" | "INTEGER" | "BIGINT" | "LONG" => {
            Kind::Int
        }
        "FLOAT" | "REAL" | "DOUBLE" => Kind::Float,
        "BOOLEAN" => Kind::Bool,
        "DATE" => Kind::Date,
        "TIMESTAMP_NTZ" => Kind::Timestamp,
        "TIMESTAMP" => Kind::TimestampTz,
        "BINARY" => Kind::Bytes,
        // DECIMAL (exact), STRING, INTERVAL, ARRAY, MAP, STRUCT, VARIANT…
        _ => Kind::Text,
    }
}

fn select_expr(name: &str, ty: &str) -> String {
    let base = ty
        .split(['(', '<'])
        .next()
        .unwrap_or(ty)
        .trim()
        .to_ascii_uppercase();
    match base.as_str() {
        "ARRAY" | "MAP" | "STRUCT" => format!("to_json({})", q(name)),
        "VARIANT" | "INTERVAL" => format!("CAST({} AS STRING)", q(name)),
        _ => q(name),
    }
}

/// One value of the `JSON_ARRAY` format: a string or null.
pub(super) fn value(kind: Kind, v: &Json) -> Result<Value, ConnectorError> {
    let Some(s) = v.as_str() else {
        return Ok(Value::Null);
    };
    let bad = || src_err(format!("unexpected value {s:?}"));
    let naive = |s: &str| {
        let s = s.trim_end_matches('Z').replace(' ', "T");
        NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S%.f").map_err(|_| bad())
    };
    Ok(match kind {
        Kind::Int => Value::Int(s.parse().map_err(|_| bad())?),
        Kind::Float => Value::Float(s.parse().map_err(|_| bad())?),
        Kind::Bool => Value::Bool(s == "true"),
        Kind::Date => Value::Date(NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| bad())?),
        Kind::Timestamp => Value::Timestamp(naive(s)?),
        Kind::TimestampTz => Value::TimestampTz(match DateTime::parse_from_rfc3339(s) {
            Ok(t) => t.with_timezone(&Utc),
            Err(_) => naive(s)?.and_utc(),
        }),
        Kind::Bytes => {
            use base64::Engine as _;
            Value::Bytes(
                base64::engine::general_purpose::STANDARD
                    .decode(s)
                    .map_err(|_| bad())?,
            )
        }
        Kind::Text => Value::Text(s.to_string()),
    })
}

struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
    warehouse: String,
    catalog: String,
}

impl Client {
    async fn new(src: &Source, t: &Target, timeout: Duration) -> Result<Self, ConnectorError> {
        if src.tls == Tls::Disable {
            return Err(ConnectorError::NotAllowed(
                "Databricks is always reached over TLS.".into(),
            ));
        }
        let http = https_client(&src.host, t, src.tls, timeout)?;
        let base = format!("https://{}:{}", src.host, t.addr.port());
        let token = if src.username.trim().is_empty() {
            src.password.clone()
        } else {
            // OAuth machine-to-machine with a service principal.
            let res = http
                .post(format!("{base}/oidc/v1/token"))
                .basic_auth(src.username.trim(), Some(&src.password))
                .header("content-type", "application/x-www-form-urlencoded")
                .body(super::form_body(&[
                    ("grant_type", "client_credentials"),
                    ("scope", "all-apis"),
                ]))
                .send()
                .await
                .map_err(|e| {
                    ConnectorError::Connect(format!(
                        "Could not reach Databricks: {}",
                        e.without_url()
                    ))
                })?;
            if !res.status().is_success() {
                return Err(ConnectorError::Connect(
                    "Databricks refused the service principal's sign-in: check the client id and secret.".into(),
                ));
            }
            let v: Json = res.json().await.map_err(|e| src_err(e.without_url()))?;
            v["access_token"]
                .as_str()
                .ok_or_else(|| src_err("no access token"))?
                .to_string()
        };
        Ok(Self {
            http,
            base,
            token,
            warehouse: src.warehouse.clone(),
            catalog: src.database.clone(),
        })
    }

    #[cfg(test)]
    fn plain(base: &str, token: &str, warehouse: &str, catalog: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            base: base.into(),
            token: token.into(),
            warehouse: warehouse.into(),
            catalog: catalog.into(),
        }
    }

    async fn json(&self, r: reqwest::RequestBuilder) -> Result<Json, ConnectorError> {
        let res = r
            .bearer_auth(&self.token)
            .header("user-agent", "rdl-connector/1.0")
            .send()
            .await
            .map_err(|e| {
                ConnectorError::Connect(format!("Could not reach Databricks: {}", e.without_url()))
            })?;
        let status = res.status();
        let v: Json = res.json().await.unwrap_or(Json::Null);
        let msg = v["message"].as_str().unwrap_or(status.as_str()).to_string();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ConnectorError::Connect(format!(
                "Databricks refused the sign-in: {msg}"
            )));
        }
        if !status.is_success() {
            return Err(src_err(format!("Databricks: {msg}")));
        }
        Ok(v)
    }

    /// Run one statement to the end; returns its final response.
    async fn run(
        &self,
        sql: &str,
        params: Json,
        external: bool,
        row_limit: Option<u64>,
        timeout: Duration,
    ) -> Result<Json, ConnectorError> {
        let mut body = json!({
            "statement": sql,
            "warehouse_id": self.warehouse,
            "catalog": self.catalog,
            "parameters": params,
            "wait_timeout": "30s",
            "on_wait_timeout": "CONTINUE",
            "format": "JSON_ARRAY",
            "disposition": if external { "EXTERNAL_LINKS" } else { "INLINE" },
        });
        if let Some(n) = row_limit {
            body["row_limit"] = json!(n);
        }
        let mut v = self
            .json(
                self.http
                    .post(format!("{}/api/2.0/sql/statements", self.base))
                    .json(&body),
            )
            .await?;
        let started = std::time::Instant::now();
        loop {
            match v["status"]["state"].as_str().unwrap_or("") {
                "SUCCEEDED" => return Ok(v),
                "PENDING" | "RUNNING" => {}
                _ => {
                    let msg = v["status"]["error"]["message"]
                        .as_str()
                        .unwrap_or("the statement did not finish");
                    return Err(src_err(format!("Databricks: {msg}")));
                }
            }
            if started.elapsed() > timeout {
                return Err(src_err(
                    "The query took longer than this deployment allows.",
                ));
            }
            let id = v["statement_id"]
                .as_str()
                .ok_or_else(|| src_err("no statement id"))?
                .to_string();
            tokio::time::sleep(Duration::from_millis(500)).await;
            v = self
                .json(
                    self.http
                        .get(format!("{}/api/2.0/sql/statements/{id}", self.base)),
                )
                .await?;
        }
    }

    /// Every row of an inline result, following its chunks.
    async fn inline_rows(&self, first: &Json) -> Result<Vec<Json>, ConnectorError> {
        let mut rows = first["result"]["data_array"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut next = first["result"]["next_chunk_internal_link"]
            .as_str()
            .map(String::from);
        while let Some(link) = next {
            let v = self
                .json(self.http.get(format!("{}{link}", self.base)))
                .await?;
            rows.extend(v["data_array"].as_array().cloned().unwrap_or_default());
            next = v["next_chunk_internal_link"].as_str().map(String::from);
        }
        Ok(rows)
    }
}

/// Fetch one external-link chunk: a JSON array of rows on cloud storage. The
/// address is checked by the connector policy and fetched without the token.
async fn fetch_chunk(
    policy: &safety::Policy,
    link: &Json,
    timeout: Duration,
) -> Result<Vec<Json>, ConnectorError> {
    let url = link["external_link"]
        .as_str()
        .ok_or_else(|| src_err("a result chunk has no link"))?;
    let u = reqwest::Url::parse(url).map_err(|_| src_err("a result chunk link is not a URL"))?;
    let host = u
        .host_str()
        .ok_or_else(|| src_err("a result chunk link has no host"))?
        .to_string();
    let local_test = cfg!(test) && u.scheme() == "http";
    let http = if local_test {
        reqwest::Client::new()
    } else {
        if u.scheme() != "https" {
            return Err(ConnectorError::NotAllowed(
                "Databricks sent a result link that is not HTTPS.".into(),
            ));
        }
        let port = u.port_or_known_default().unwrap_or(443);
        let addrs = policy
            .check(&host, port, false)
            .await
            .map_err(ConnectorError::NotAllowed)?;
        https_client(
            &host,
            &Target {
                host: host.clone(),
                addr: addrs[0],
            },
            Tls::VerifyFull,
            timeout,
        )?
    };
    let mut r = http.get(u);
    if let Some(h) = link["http_headers"].as_object() {
        for (k, v) in h {
            if let Some(v) = v
                .as_str()
                .filter(|_| !k.eq_ignore_ascii_case("authorization"))
            {
                r = r.header(k, v);
            }
        }
    }
    let res = r.send().await.map_err(|e| {
        ConnectorError::Connect(format!(
            "Could not read a result chunk: {}",
            e.without_url()
        ))
    })?;
    if !res.status().is_success() {
        return Err(src_err(format!(
            "A result chunk could not be read ({}).",
            res.status()
        )));
    }
    res.json::<Vec<Json>>()
        .await
        .map_err(|e| src_err(e.without_url()))
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    list_via(&Client::new(src, t, timeout).await?, timeout).await
}

async fn list_via(c: &Client, timeout: Duration) -> Result<Vec<SourceTable>, ConnectorError> {
    let sql = format!(
        "SELECT table_schema, table_name, column_name, data_type FROM {}.information_schema.columns \
         WHERE table_schema <> 'information_schema' ORDER BY table_schema, table_name, ordinal_position LIMIT 50000",
        q(&c.catalog)
    );
    let first = c.run(&sql, json!([]), false, None, timeout).await?;
    let rows = c
        .inline_rows(&first)
        .await?
        .into_iter()
        .map(|r| {
            let s = |i: usize| r[i].as_str().unwrap_or_default().to_string();
            (s(0), s(1), s(2), s(3))
        })
        .collect();
    Ok(group(rows, kind))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn export(
    src: &Source,
    t: &Target,
    policy: &safety::Policy,
    schema: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    export_via(
        &Client::new(src, t, limits.timeout).await?,
        policy,
        schema,
        table,
        cursor,
        limits,
        out,
    )
    .await
}

async fn export_via(
    c: &Client,
    policy: &safety::Policy,
    schema: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    let meta = c
        .run(
            &format!(
                "SELECT column_name, data_type FROM {}.information_schema.columns WHERE table_schema = :s AND table_name = :t ORDER BY ordinal_position",
                q(&c.catalog)
            ),
            json!([{ "name": "s", "value": schema, "type": "STRING" }, { "name": "t", "value": table, "type": "STRING" }]),
            false,
            None,
            limits.timeout,
        )
        .await?;
    let cols: Vec<super::Col> = c
        .inline_rows(&meta)
        .await?
        .into_iter()
        .map(|r| {
            let ty = r[1].as_str().unwrap_or_default().to_string();
            super::Col {
                name: r[0].as_str().unwrap_or_default().to_string(),
                kind: kind(&ty),
                source_type: ty,
            }
        })
        .collect();
    let cursor_col = pick(&cols, cursor)?;
    let list = cols
        .iter()
        .map(|c| select_expr(&c.name, &c.source_type))
        .collect::<Vec<_>>()
        .join(", ");
    let from = format!("{}.{}.{}", q(&c.catalog), q(schema), q(table));
    let (sql, params) = match (cursor_col, cursor.and_then(|c| c.after.as_deref())) {
        (Some(col), Some(after)) => {
            parse_cursor(col.kind, after)?;
            let ty = match col.kind {
                Kind::Int => "BIGINT",
                Kind::Date => "DATE",
                Kind::Timestamp => "TIMESTAMP_NTZ",
                _ => "TIMESTAMP",
            };
            let k = q(&col.name);
            (
                format!("SELECT {list} FROM {from} WHERE {k} > :after ORDER BY {k}"),
                json!([{ "name": "after", "value": after, "type": ty }]),
            )
        }
        (Some(col), None) => (
            format!("SELECT {list} FROM {from} ORDER BY {}", q(&col.name)),
            json!([]),
        ),
        (None, _) => (format!("SELECT {list} FROM {from}"), json!([])),
    };
    // One row past the limit, so an oversized table is refused rather than cut short.
    let first = c
        .run(
            &sql,
            params,
            true,
            Some(limits.max_rows.saturating_add(1)),
            limits.timeout,
        )
        .await?;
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
    let mut links = first["result"]["external_links"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    while let Some(link) = links.first().cloned() {
        links.remove(0);
        for row in fetch_chunk(policy, &link, limits.timeout).await? {
            let row = row
                .as_array()
                .ok_or_else(|| src_err("a result row is not a list"))?;
            let vals = cols
                .iter()
                .zip(row)
                .map(|(col, v)| value(col.kind, v))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(i) = cursor_idx {
                max.see(&vals[i]);
            }
            sink.push_row(vals)?;
        }
        if links.is_empty()
            && let Some(next) = link["next_chunk_internal_link"].as_str()
        {
            let v = c.json(c.http.get(format!("{}{next}", c.base))).await?;
            links = v["external_links"].as_array().cloned().unwrap_or_default();
        }
    }
    let rows = sink.finish()?;
    Ok(Exported {
        rows,
        max_cursor: max.into_string(),
    })
}

/// EN-2.5: row count and non-null counts.
pub(super) async fn counts(
    src: &Source,
    t: &Target,
    schema: &str,
    table: &str,
    cols: &[String],
    timeout: Duration,
) -> Result<Vec<i64>, ConnectorError> {
    let c = Client::new(src, t, timeout).await?;
    let list = std::iter::once("COUNT(*)".to_string())
        .chain(cols.iter().map(|x| format!("COUNT({})", q(x))))
        .collect::<Vec<_>>()
        .join(", ");
    let v = c
        .run(
            &format!(
                "SELECT {list} FROM {}.{}.{}",
                q(&c.catalog),
                q(schema),
                q(table)
            ),
            json!([]),
            false,
            None,
            timeout,
        )
        .await?;
    v["result"]["data_array"][0]
        .as_array()
        .ok_or_else(|| src_err("no counts"))?
        .iter()
        .map(|x| {
            x.as_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| src_err("bad count"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn types_and_values() {
        assert_eq!(kind("BIGINT"), Kind::Int);
        assert_eq!(kind("DECIMAL(10,2)"), Kind::Text);
        assert_eq!(kind("TIMESTAMP"), Kind::TimestampTz);
        assert_eq!(kind("TIMESTAMP_NTZ"), Kind::Timestamp);
        assert_eq!(kind("ARRAY<INT>"), Kind::Text);
        assert_eq!(select_expr("tags", "ARRAY<STRING>"), "to_json(`tags`)");
        assert_eq!(q("odd`name"), "`odd``name`");
        assert_eq!(value(Kind::Int, &json!("42")).unwrap(), Value::Int(42));
        assert_eq!(
            value(Kind::TimestampTz, &json!("2026-01-05T10:00:00.000Z")).unwrap(),
            Value::TimestampTz(DateTime::from_timestamp(1767607200, 0).unwrap())
        );
        assert_eq!(
            value(Kind::Timestamp, &json!("2026-01-05T10:00:00.5")).unwrap(),
            Value::Timestamp(
                NaiveDate::from_ymd_opt(2026, 1, 5)
                    .unwrap()
                    .and_hms_milli_opt(10, 0, 0, 500)
                    .unwrap()
            )
        );
        assert_eq!(
            value(Kind::Bytes, &json!("yv4=")).unwrap(),
            Value::Bytes(vec![0xca, 0xfe])
        );
        assert_eq!(value(Kind::Text, &Json::Null).unwrap(), Value::Null);
        assert!(value(Kind::Date, &json!("x")).is_err());
    }

    type Seen = Arc<Mutex<Vec<Json>>>;

    /// A stand-in for the Statement Execution API and the storage behind its links.
    async fn fake() -> (String, Seen) {
        use axum::extract::State;
        let seen: Seen = Default::default();
        async fn post(
            State((seen, base)): State<(Seen, String)>,
            headers: axum::http::HeaderMap,
            axum::Json(b): axum::Json<Json>,
        ) -> axum::Json<Json> {
            assert_eq!(headers["authorization"], "Bearer dapi-1");
            assert_eq!(
                (b["warehouse_id"].clone(), b["catalog"].clone()),
                (json!("wh1"), json!("main"))
            );
            seen.lock().unwrap().push(b.clone());
            let sql = b["statement"].as_str().unwrap();
            if sql.contains("table_name = :t") {
                return axum::Json(
                    json!({"statement_id": "m", "status": {"state": "SUCCEEDED"},
                    "result": {"data_array": [["id", "BIGINT"], ["name", "STRING"], ["score", "DECIMAL(5,2)"], ["seen", "TIMESTAMP"], ["tags", "ARRAY<STRING>"]]}}),
                );
            }
            if sql.contains("information_schema.columns") {
                return axum::Json(
                    json!({"statement_id": "l", "status": {"state": "SUCCEEDED"},
                    "result": {"data_array": [["clinic", "visits", "id", "BIGINT"]], "next_chunk_internal_link": "/api/2.0/sql/statements/l/result/chunks/1"}}),
                );
            }
            assert_eq!(b["disposition"], "EXTERNAL_LINKS");
            // Still running at first: the client polls.
            let _ = base;
            axum::Json(json!({"statement_id": "q1", "status": {"state": "RUNNING"}}))
        }
        async fn status(
            State((_, base)): State<(Seen, String)>,
            axum::extract::Path(id): axum::extract::Path<String>,
        ) -> axum::Json<Json> {
            assert_eq!(id, "q1");
            axum::Json(
                json!({"statement_id": "q1", "status": {"state": "SUCCEEDED"},
                "result": {"external_links": [{"chunk_index": 0, "external_link": format!("{base}/storage/0"), "http_headers": {"x-ms-blob-type": "BlockBlob"},
                                               "next_chunk_internal_link": "/api/2.0/sql/statements/q1/result/chunks/1"}]}}),
            )
        }
        async fn chunk(
            State((_, base)): State<(Seen, String)>,
            axum::extract::Path((id, n)): axum::extract::Path<(String, u32)>,
        ) -> axum::Json<Json> {
            match (id.as_str(), n) {
                ("l", 1) => axum::Json(
                    json!({"data_array": [["clinic", "visits", "seen", "TIMESTAMP"], ["raw", "notes", "body", "STRING"]]}),
                ),
                ("q1", 1) => axum::Json(
                    json!({"external_links": [{"chunk_index": 1, "external_link": format!("{base}/storage/1")}]}),
                ),
                other => panic!("unexpected chunk {other:?}"),
            }
        }
        async fn storage(
            headers: axum::http::HeaderMap,
            axum::extract::Path(n): axum::extract::Path<u32>,
        ) -> axum::Json<Json> {
            assert!(
                headers.get("authorization").is_none(),
                "the Databricks token never goes to storage"
            );
            match n {
                0 => {
                    assert_eq!(headers["x-ms-blob-type"], "BlockBlob");
                    axum::Json(json!([
                        ["1", "Ana", "71.50", "2026-01-05T10:00:00.000Z", "[\"a\"]"],
                        ["2", null, "8.00", "2026-01-05T11:00:00.000Z", null]
                    ]))
                }
                _ => axum::Json(json!([[
                    "5",
                    "Eve",
                    "9.10",
                    "2026-01-05T12:00:00.000Z",
                    "[]"
                ]])),
            }
        }
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let app = axum::Router::new()
            .route("/api/2.0/sql/statements", axum::routing::post(post))
            .route("/api/2.0/sql/statements/{id}", axum::routing::get(status))
            .route(
                "/api/2.0/sql/statements/{id}/result/chunks/{n}",
                axum::routing::get(chunk),
            )
            .route("/storage/{n}", axum::routing::get(storage))
            .with_state((seen.clone(), base.clone()));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (base, seen)
    }

    #[tokio::test]
    async fn lists_and_exports_through_external_links() {
        let (base, seen) = fake().await;
        let c = Client::plain(&base, "dapi-1", "wh1", "main");
        let limits = Limits {
            max_rows: 100,
            max_bytes: 1 << 20,
            timeout: Duration::from_secs(20),
        };
        let tables = list_via(&c, limits.timeout).await.unwrap();
        let names: Vec<String> = tables
            .iter()
            .map(|t| format!("{}.{}", t.schema, t.name))
            .collect();
        assert_eq!(
            names,
            ["clinic.visits", "raw.notes"],
            "rows from both inline chunks"
        );
        assert_eq!(tables[0].columns.len(), 2);

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        let cur = Cursor {
            column: "id".into(),
            after: Some("0".into()),
        };
        let e = export_via(
            &c,
            &safety::Policy::default(),
            "clinic",
            "visits",
            Some(&cur),
            limits,
            &out,
        )
        .await
        .unwrap();
        assert_eq!(
            e,
            Exported {
                rows: 3,
                max_cursor: Some("5".into())
            }
        );
        let q = seen.lock().unwrap().last().cloned().unwrap();
        assert_eq!(
            q["statement"],
            "SELECT `id`, `name`, `score`, `seen`, to_json(`tags`) FROM `main`.`clinic`.`visits` WHERE `id` > :after ORDER BY `id`"
        );
        assert_eq!(
            q["parameters"],
            json!([{ "name": "after", "value": "0", "type": "BIGINT" }])
        );
        assert_eq!(q["row_limit"], 101, "one row past the limit");

        let f = std::fs::File::open(&out).unwrap();
        let r = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(f)
            .unwrap()
            .build()
            .unwrap();
        let batch = r.map(Result::unwrap).next().unwrap();
        let fields: Vec<String> = batch
            .schema()
            .fields()
            .iter()
            .map(|f| format!("{}:{}", f.name(), f.data_type()))
            .collect();
        assert_eq!(fields[0], "id:Int64");
        assert_eq!(fields[2], "score:Utf8", "decimals stay exact");
        assert!(
            fields[3].starts_with("seen:Timestamp(µs, \"+00:00\""),
            "{fields:?}"
        );
    }
}
