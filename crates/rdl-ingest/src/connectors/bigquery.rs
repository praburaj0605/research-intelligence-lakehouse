//! Google BigQuery through its REST API (EN-2.4, TD-065). `database` is the
//! project, the secret a service account key (JSON). The key signs a JWT for a
//! read-only OAuth token; no client library. Queries are standard SQL with
//! typed named parameters and a cap on bytes billed, so an import cannot run up
//! a large bill. Listing reads `INFORMATION_SCHEMA.COLUMNS` once per location;
//! an export reads the table's schema with `tables.get` (free) first.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls, group,
    https_client, parse_cursor, pick, safety,
};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

const API: &str = "bigquery.googleapis.com";
const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const SCOPE: &str = "https://www.googleapis.com/auth/bigquery.readonly";
const PAGE: u32 = 10_000;

fn src_err(m: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::Source(m.to_string())
}

/// Backticked identifier; a backtick or backslash is escaped with a backslash.
fn q(name: &str) -> String {
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

/// A BigQuery type (`tables.get` field type or INFORMATION_SCHEMA `data_type`) → export kind.
pub(super) fn kind(ty: &str) -> Kind {
    let base = ty.split(['(', '<']).next().unwrap_or(ty).trim();
    match base.to_ascii_uppercase().as_str() {
        "INTEGER" | "INT64" => Kind::Int,
        "FLOAT" | "FLOAT64" => Kind::Float,
        "BOOLEAN" | "BOOL" => Kind::Bool,
        "DATE" => Kind::Date,
        "DATETIME" => Kind::Timestamp,
        "TIMESTAMP" => Kind::TimestampTz,
        "BYTES" => Kind::Bytes,
        // NUMERIC / BIGNUMERIC (exact), STRING, TIME, JSON, GEOGRAPHY, STRUCT, ARRAY…
        _ => Kind::Text,
    }
}

/// A column as the export selects it: repeated and nested fields as JSON text.
fn select_expr(name: &str, ty: &str, repeated: bool) -> String {
    let base = ty
        .split(['(', '<'])
        .next()
        .unwrap_or(ty)
        .trim()
        .to_ascii_uppercase();
    if repeated {
        return format!("TO_JSON_STRING({})", q(name));
    }
    match base.as_str() {
        "NUMERIC" | "BIGNUMERIC" | "TIME" | "INTERVAL" => format!("CAST({} AS STRING)", q(name)),
        "RECORD" | "STRUCT" | "ARRAY" | "JSON" | "GEOGRAPHY" | "RANGE" => {
            format!("TO_JSON_STRING({})", q(name))
        }
        _ => q(name),
    }
}

/// One cell (`{"v": …}`), with timestamps as microseconds (`useInt64Timestamp`).
pub(super) fn value(kind: Kind, v: &Json) -> Result<Value, ConnectorError> {
    let Some(s) = v.as_str() else {
        return Ok(Value::Null);
    };
    let bad = || src_err(format!("unexpected value {s:?}"));
    Ok(match kind {
        Kind::Int => Value::Int(s.parse().map_err(|_| bad())?),
        Kind::Float => Value::Float(s.parse().map_err(|_| bad())?),
        Kind::Bool => Value::Bool(s == "true"),
        Kind::Date => Value::Date(NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| bad())?),
        Kind::Timestamp => Value::Timestamp(
            NaiveDateTime::parse_from_str(&s.replace(' ', "T"), "%Y-%m-%dT%H:%M:%S%.f")
                .map_err(|_| bad())?,
        ),
        Kind::TimestampTz => Value::TimestampTz(
            DateTime::from_timestamp_micros(s.parse().map_err(|_| bad())?).ok_or_else(bad)?,
        ),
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

/// A read-only access token from a service account key.
async fn token(
    src: &Source,
    policy: &safety::Policy,
    timeout: Duration,
) -> Result<String, ConnectorError> {
    let key: Json = serde_json::from_str(&src.password).map_err(|_| {
        ConnectorError::Connect("The secret must be a service account key (JSON).".into())
    })?;
    let (Some(email), Some(pem)) = (key["client_email"].as_str(), key["private_key"].as_str())
    else {
        return Err(ConnectorError::Connect(
            "The service account key has no client_email or private_key.".into(),
        ));
    };
    // The key's own token_uri is not followed: only Google's token endpoint gets the assertion.
    if key["token_uri"].as_str().is_some_and(|u| u != TOKEN_URI) {
        return Err(ConnectorError::NotAllowed(format!(
            "The key's token_uri must be {TOKEN_URI}."
        )));
    }
    let now = chrono::Utc::now().timestamp();
    let claims =
        json!({ "iss": email, "scope": SCOPE, "aud": TOKEN_URI, "iat": now, "exp": now + 3600 });
    let enc = jsonwebtoken::EncodingKey::from_rsa_pem(pem.as_bytes()).map_err(|_| {
        ConnectorError::Connect(
            "The service account key's private_key is not a valid RSA key.".into(),
        )
    })?;
    let jwt = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &enc,
    )
    .map_err(src_err)?;
    let host = "oauth2.googleapis.com";
    let addrs = policy
        .check(host, 443, false)
        .await
        .map_err(ConnectorError::NotAllowed)?;
    let http = https_client(
        host,
        &Target {
            host: host.into(),
            addr: addrs[0],
        },
        Tls::VerifyFull,
        timeout,
    )?;
    let res = http
        .post(TOKEN_URI)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(super::form_body(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", jwt.as_str()),
        ]))
        .send()
        .await
        .map_err(|e| {
            ConnectorError::Connect(format!("Could not reach Google: {}", e.without_url()))
        })?;
    let v: Json = res.json().await.unwrap_or(Json::Null);
    v["access_token"].as_str().map(String::from).ok_or_else(|| {
        ConnectorError::Connect(format!(
            "Google refused the service account: {}",
            v["error_description"].as_str().unwrap_or("check the key")
        ))
    })
}

struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
    project: String,
    max_billed: u64,
}

impl Client {
    async fn new(
        src: &Source,
        t: &Target,
        policy: &safety::Policy,
        limits: Limits,
    ) -> Result<Self, ConnectorError> {
        if src.host != API {
            return Err(ConnectorError::NotAllowed(format!(
                "BigQuery is reached at {API}."
            )));
        }
        let http = https_client(&src.host, t, Tls::VerifyFull, limits.timeout)?;
        Ok(Self {
            http,
            base: format!("https://{API}/bigquery/v2/projects/{}", enc(&src.database)),
            token: token(src, policy, limits.timeout).await?,
            project: src.database.clone(),
            max_billed: billing_cap(limits),
        })
    }

    #[cfg(test)]
    fn plain(base: &str, project: &str, max_billed: u64) -> Self {
        Self {
            http: reqwest::Client::new(),
            base: format!("{base}/bigquery/v2/projects/{project}"),
            token: "ya29.test".into(),
            project: project.into(),
            max_billed,
        }
    }

    async fn json(&self, r: reqwest::RequestBuilder) -> Result<Json, ConnectorError> {
        let res = r.bearer_auth(&self.token).send().await.map_err(|e| {
            ConnectorError::Connect(format!("Could not reach BigQuery: {}", e.without_url()))
        })?;
        let status = res.status();
        let v: Json = res.json().await.unwrap_or(Json::Null);
        let msg = v["error"]["message"]
            .as_str()
            .unwrap_or(status.as_str())
            .to_string();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ConnectorError::Connect(format!(
                "BigQuery refused access: {msg}"
            )));
        }
        if !status.is_success() {
            return Err(src_err(format!("BigQuery: {msg}")));
        }
        Ok(v)
    }

    /// Run a query and call `each` for every page of rows (the first page has the schema).
    async fn query(
        &self,
        sql: &str,
        params: Json,
        location: Option<&str>,
        timeout: Duration,
        mut each: impl FnMut(&Json) -> Result<(), ConnectorError>,
    ) -> Result<(), ConnectorError> {
        let mut body = json!({
            "query": sql,
            "useLegacySql": false,
            "parameterMode": "NAMED",
            "queryParameters": params,
            "maximumBytesBilled": self.max_billed.to_string(),
            "timeoutMs": 10_000,
            "maxResults": PAGE,
            "formatOptions": { "useInt64Timestamp": true },
        });
        if let Some(l) = location {
            body["location"] = json!(l);
        }
        let started = std::time::Instant::now();
        let mut page = self
            .json(self.http.post(format!("{}/queries", self.base)).json(&body))
            .await?;
        let job = page["jobReference"]["jobId"]
            .as_str()
            .ok_or_else(|| src_err("no job id"))?
            .to_string();
        let loc = page["jobReference"]["location"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        loop {
            if page["jobComplete"] == json!(true) {
                each(&page)?;
            } else if started.elapsed() > timeout {
                return Err(src_err(
                    "The query took longer than this deployment allows.",
                ));
            }
            let token = page["pageToken"].as_str().map(String::from);
            if page["jobComplete"] == json!(true) && token.is_none() {
                return Ok(());
            }
            let mut url = reqwest::Url::parse(&format!("{}/queries/{}", self.base, enc(&job)))
                .map_err(src_err)?;
            {
                let mut qp = url.query_pairs_mut();
                qp.append_pair("location", &loc)
                    .append_pair("timeoutMs", "10000")
                    .append_pair("maxResults", &PAGE.to_string());
                qp.append_pair("formatOptions.useInt64Timestamp", "true");
                if let Some(t) = &token {
                    qp.append_pair("pageToken", t);
                }
            }
            page = self.json(self.http.get(url)).await?;
        }
    }
}

fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// Bytes a query may bill: ten times the export limit, at least 1 GiB.
fn billing_cap(limits: Limits) -> u64 {
    limits.max_bytes.saturating_mul(10).max(1 << 30)
}

fn cells(row: &Json) -> Vec<Json> {
    row["f"]
        .as_array()
        .map(|f| f.iter().map(|c| c["v"].clone()).collect())
        .unwrap_or_default()
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    policy: &safety::Policy,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let limits = Limits {
        max_rows: 0,
        max_bytes: 0,
        timeout,
    };
    list_via(&Client::new(src, t, policy, limits).await?, timeout).await
}

async fn list_via(c: &Client, timeout: Duration) -> Result<Vec<SourceTable>, ConnectorError> {
    // Datasets by location: one INFORMATION_SCHEMA query per location.
    let mut locations: BTreeMap<String, ()> = BTreeMap::new();
    let mut page_token: Option<String> = None;
    loop {
        let mut url = reqwest::Url::parse(&format!("{}/datasets", c.base)).map_err(src_err)?;
        url.query_pairs_mut().append_pair("maxResults", "1000");
        if let Some(t) = &page_token {
            url.query_pairs_mut().append_pair("pageToken", t);
        }
        let v = c.json(c.http.get(url)).await?;
        for d in v["datasets"].as_array().into_iter().flatten() {
            locations.insert(
                d["location"].as_str().unwrap_or("US").to_ascii_lowercase(),
                (),
            );
        }
        page_token = v["nextPageToken"].as_str().map(String::from);
        if page_token.is_none() {
            break;
        }
    }
    let mut rows = Vec::new();
    for loc in locations.keys() {
        let sql = format!(
            "SELECT table_schema, table_name, column_name, data_type FROM {}.{}.INFORMATION_SCHEMA.COLUMNS \
             ORDER BY table_schema, table_name, ordinal_position LIMIT 50000",
            q(&c.project),
            q(&format!("region-{loc}"))
        );
        c.query(&sql, json!([]), Some(loc), timeout, |page| {
            for r in page["rows"].as_array().into_iter().flatten() {
                let v = cells(r);
                let s = |i: usize| {
                    v.get(i)
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .to_string()
                };
                rows.push((s(0), s(1), s(2), s(3)));
            }
            Ok(())
        })
        .await?;
    }
    Ok(group(rows, kind))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn export(
    src: &Source,
    t: &Target,
    policy: &safety::Policy,
    dataset: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    export_via(
        &Client::new(src, t, policy, limits).await?,
        dataset,
        table,
        cursor,
        limits,
        out,
    )
    .await
}

async fn export_via(
    c: &Client,
    dataset: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    let meta = c
        .json(c.http.get(format!(
            "{}/datasets/{}/tables/{}",
            c.base,
            enc(dataset),
            enc(table)
        )))
        .await
        .map_err(|e| match e {
            ConnectorError::Source(m) if m.contains("Not found") => {
                ConnectorError::NotFound("The table was not found.".into())
            }
            other => other,
        })?;
    let fields = meta["schema"]["fields"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let cols: Vec<(super::Col, bool)> = fields
        .iter()
        .map(|f| {
            let ty = f["type"].as_str().unwrap_or("STRING").to_string();
            let repeated = f["mode"] == "REPEATED";
            let k = if repeated { Kind::Text } else { kind(&ty) };
            (
                super::Col {
                    name: f["name"].as_str().unwrap_or_default().to_string(),
                    kind: k,
                    source_type: ty,
                },
                repeated,
            )
        })
        .collect();
    let plain: Vec<super::Col> = cols.iter().map(|(c, _)| c.clone()).collect();
    let cursor_col = pick(&plain, cursor)?;
    let list = cols
        .iter()
        .map(|(c, rep)| select_expr(&c.name, &c.source_type, *rep))
        .collect::<Vec<_>>()
        .join(", ");
    let from = format!("{}.{}.{}", q(&c.project), q(dataset), q(table));
    let (sql, params) = match (cursor_col, cursor.and_then(|c| c.after.as_deref())) {
        (Some(col), Some(after)) => {
            parse_cursor(col.kind, after)?;
            let ty = match col.kind {
                Kind::Int => "INT64",
                Kind::Date => "DATE",
                Kind::Timestamp => "DATETIME",
                _ => "TIMESTAMP",
            };
            let k = q(&col.name);
            (
                format!("SELECT {list} FROM {from} WHERE {k} > @after ORDER BY {k}"),
                json!([{ "name": "after", "parameterType": { "type": ty }, "parameterValue": { "value": after } }]),
            )
        }
        (Some(col), None) => (
            format!("SELECT {list} FROM {from} ORDER BY {}", q(&col.name)),
            json!([]),
        ),
        (None, _) => (format!("SELECT {list} FROM {from}"), json!([])),
    };
    let mut sink = Sink::create(
        out,
        plain
            .iter()
            .map(|c| Column {
                name: c.name.clone(),
                kind: c.kind,
            })
            .collect(),
        limits.max_rows,
        limits.max_bytes,
    )?;
    let cursor_idx = cursor_col.and_then(|c| plain.iter().position(|x| x.name == c.name));
    let mut max = MaxCursor::default();
    c.query(
        &sql,
        params,
        meta["location"].as_str(),
        limits.timeout,
        |page| {
            for r in page["rows"].as_array().into_iter().flatten() {
                let vals = plain
                    .iter()
                    .zip(cells(r))
                    .map(|(col, v)| value(col.kind, &v))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(i) = cursor_idx {
                    max.see(&vals[i]);
                }
                sink.push_row(vals)?;
            }
            Ok(())
        },
    )
    .await?;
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
    policy: &safety::Policy,
    dataset: &str,
    table: &str,
    cols: &[String],
    timeout: Duration,
) -> Result<Vec<i64>, ConnectorError> {
    let limits = Limits {
        max_rows: 0,
        max_bytes: 0,
        timeout,
    };
    let c = Client::new(src, t, policy, limits).await?;
    let list = std::iter::once("COUNT(*)".to_string())
        .chain(cols.iter().map(|x| format!("COUNT({})", q(x))))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {list} FROM {}.{}.{}",
        q(&c.project),
        q(dataset),
        q(table)
    );
    let mut out = Vec::new();
    c.query(&sql, json!([]), None, timeout, |page| {
        if let Some(r) = page["rows"].get(0) {
            out = cells(r)
                .iter()
                .map(|v| v.as_str().and_then(|s| s.parse().ok()).unwrap_or(0))
                .collect();
        }
        Ok(())
    })
    .await?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn types_and_values() {
        assert_eq!(kind("INT64"), Kind::Int);
        assert_eq!(kind("NUMERIC(10, 2)"), Kind::Text);
        assert_eq!(kind("TIMESTAMP"), Kind::TimestampTz);
        assert_eq!(kind("ARRAY<STRING>"), Kind::Text);
        assert_eq!(
            select_expr("tags", "STRING", true),
            "TO_JSON_STRING(`tags`)"
        );
        assert_eq!(
            select_expr("amount", "NUMERIC", false),
            "CAST(`amount` AS STRING)"
        );
        assert_eq!(q("odd`na\\me"), "`odd\\`na\\\\me`");
        assert_eq!(
            value(Kind::TimestampTz, &json!("1767607200000000")).unwrap(),
            Value::TimestampTz(DateTime::from_timestamp(1767607200, 0).unwrap())
        );
        assert_eq!(
            value(Kind::Timestamp, &json!("2026-01-05T10:00:00.250000")).unwrap(),
            Value::Timestamp(
                NaiveDate::from_ymd_opt(2026, 1, 5)
                    .unwrap()
                    .and_hms_milli_opt(10, 0, 0, 250)
                    .unwrap()
            )
        );
        assert_eq!(
            value(Kind::Bool, &json!("true")).unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            value(Kind::Bytes, &json!("yv4=")).unwrap(),
            Value::Bytes(vec![0xca, 0xfe])
        );
        assert_eq!(value(Kind::Int, &Json::Null).unwrap(), Value::Null);
        let l = |mb: u64| Limits {
            max_rows: 1,
            max_bytes: mb << 20,
            timeout: Duration::from_secs(1),
        };
        assert_eq!(billing_cap(l(64)), 1 << 30);
        assert_eq!(billing_cap(l(1024)), 10 << 30);
    }

    #[tokio::test]
    async fn service_account_keys_are_checked_before_any_request() {
        let mut src = Source {
            kind: "bigquery".into(),
            host: API.into(),
            port: 443,
            database: "proj".into(),
            username: String::new(),
            password: "not json".into(),
            tls: Tls::VerifyFull,
            path: String::new(),
            oauth_scope: String::new(),
            warehouse: String::new(),
            role_name: String::new(),
            catalogs: None,
            agent: None,
        };
        let p = safety::Policy::default();
        assert!(
            token(&src, &p, Duration::from_secs(1))
                .await
                .unwrap_err()
                .to_string()
                .contains("service account key")
        );
        src.password = json!({ "client_email": "a@b", "private_key": "x", "token_uri": "https://evil.example/token" }).to_string();
        assert!(
            matches!(
                token(&src, &p, Duration::from_secs(1)).await,
                Err(ConnectorError::NotAllowed(_))
            ),
            "a foreign token_uri is refused"
        );
    }

    type Seen = Arc<Mutex<Vec<Json>>>;

    /// A stand-in for the REST API: datasets in two locations, a query that is
    /// not complete at first, and results in two pages.
    async fn fake() -> (String, Seen) {
        use axum::extract::{Path as P, Query, State};
        use std::collections::HashMap;
        let seen: Seen = Default::default();
        async fn datasets(headers: axum::http::HeaderMap) -> axum::Json<Json> {
            assert_eq!(headers["authorization"], "Bearer ya29.test");
            axum::Json(
                json!({"datasets": [{"datasetReference": {"datasetId": "clinic"}, "location": "EU"}, {"datasetReference": {"datasetId": "raw"}, "location": "US"}]}),
            )
        }
        async fn table(P((ds, t)): P<(String, String)>) -> axum::Json<Json> {
            assert_eq!((ds.as_str(), t.as_str()), ("clinic", "visits"));
            axum::Json(json!({"location": "EU", "schema": {"fields": [
                {"name": "id", "type": "INTEGER"}, {"name": "amount", "type": "NUMERIC"}, {"name": "seen", "type": "TIMESTAMP"},
                {"name": "tags", "type": "STRING", "mode": "REPEATED"}]}}))
        }
        async fn query(
            State(seen): State<Seen>,
            axum::Json(b): axum::Json<Json>,
        ) -> axum::Json<Json> {
            seen.lock().unwrap().push(b.clone());
            let sql = b["query"].as_str().unwrap();
            if sql.contains("INFORMATION_SCHEMA") {
                let row = if b["location"] == "eu" {
                    json!(["clinic", "visits", "id", "INT64"])
                } else {
                    json!(["raw", "notes", "body", "STRING"])
                };
                let f: Vec<Json> = row
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| json!({"v": v}))
                    .collect();
                return axum::Json(
                    json!({"jobReference": {"jobId": "l", "location": b["location"]}, "jobComplete": true, "rows": [{"f": f}]}),
                );
            }
            axum::Json(
                json!({"jobReference": {"jobId": "q1", "location": "EU"}, "jobComplete": false}),
            )
        }
        async fn results(
            P(job): P<String>,
            Query(q): Query<HashMap<String, String>>,
        ) -> axum::Json<Json> {
            assert_eq!(
                (
                    job.as_str(),
                    q["location"].as_str(),
                    q["formatOptions.useInt64Timestamp"].as_str()
                ),
                ("q1", "EU", "true")
            );
            let row = |id: &str, amt: Json, seen: Json, tags: Json| json!({"f": [{"v": id}, {"v": amt}, {"v": seen}, {"v": tags}]});
            match q.get("pageToken").map(String::as_str) {
                None => axum::Json(json!({"jobComplete": true, "pageToken": "p2", "rows": [
                    row("1", json!("71.50"), json!("1767607200000000"), json!("[\"a\"]")),
                    row("2", Json::Null, json!("1767610800000000"), json!("[]"))]})),
                Some("p2") => axum::Json(
                    json!({"jobComplete": true, "rows": [row("7", json!("9.10"), json!("1767614400000000"), Json::Null)]}),
                ),
                other => panic!("unexpected page {other:?}"),
            }
        }
        let app = axum::Router::new()
            .route(
                "/bigquery/v2/projects/proj/datasets",
                axum::routing::get(datasets),
            )
            .route(
                "/bigquery/v2/projects/proj/datasets/{ds}/tables/{t}",
                axum::routing::get(table),
            )
            .route(
                "/bigquery/v2/projects/proj/queries",
                axum::routing::post(query),
            )
            .route(
                "/bigquery/v2/projects/proj/queries/{job}",
                axum::routing::get(results),
            )
            .with_state(seen.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (base, seen)
    }

    #[tokio::test]
    async fn lists_by_location_and_exports_every_page() {
        let (base, seen) = fake().await;
        let c = Client::plain(&base, "proj", 1 << 30);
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
            "one query per location"
        );
        let first = seen.lock().unwrap()[0].clone();
        assert_eq!(
            first["query"]
                .as_str()
                .unwrap()
                .split(" FROM ")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap(),
            "`proj`.`region-eu`.INFORMATION_SCHEMA.COLUMNS"
        );

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        let cur = Cursor {
            column: "id".into(),
            after: Some("0".into()),
        };
        let e = export_via(&c, "clinic", "visits", Some(&cur), limits, &out)
            .await
            .unwrap();
        assert_eq!(
            e,
            Exported {
                rows: 3,
                max_cursor: Some("7".into())
            }
        );
        let q = seen.lock().unwrap().last().cloned().unwrap();
        assert_eq!(
            q["query"],
            "SELECT `id`, CAST(`amount` AS STRING), `seen`, TO_JSON_STRING(`tags`) FROM `proj`.`clinic`.`visits` WHERE `id` > @after ORDER BY `id`"
        );
        assert_eq!(q["queryParameters"][0]["parameterType"]["type"], "INT64");
        assert_eq!(
            (q["maximumBytesBilled"].clone(), q["location"].clone()),
            (json!("1073741824"), json!("EU")),
            "billing is capped"
        );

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
        assert_eq!(fields[1], "amount:Utf8", "NUMERIC stays exact");
        assert!(
            fields[2].starts_with("seen:Timestamp(µs, \"+00:00\""),
            "{fields:?}"
        );
    }
}
