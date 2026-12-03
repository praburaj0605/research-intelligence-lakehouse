//! Snowflake through its SQL API (EN-2.3, TD-063): HTTPS and JSON, so there is
//! no driver to install. Sign-in with a key pair (a JWT signed with the user's
//! PKCS#8 private key) or a programmatic access token. Results arrive as text
//! in partitions; types come from the result metadata.

use super::sink::{Column, Kind, Sink, Value};
use super::{
    ConnectorError, Cursor, Exported, Limits, MaxCursor, Source, SourceTable, Target, Tls, group,
    parse_cursor, pick, quote,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value as Json, json};
use std::path::Path;
use std::time::Duration;

fn src_err(m: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::Source(m.to_string())
}

/// Snowflake column type (as INFORMATION_SCHEMA or the result metadata names it) → export kind.
pub(super) fn kind(ty: &str, scale: Option<i64>) -> Kind {
    match ty.to_ascii_lowercase().as_str() {
        "fixed" | "number" | "decimal" | "numeric" | "int" | "integer" | "bigint" | "smallint"
        | "tinyint" | "byteint" => {
            if scale.unwrap_or(0) == 0 {
                Kind::Int
            } else {
                Kind::Text
            }
        }
        "real" | "float" | "float4" | "float8" | "double" | "double precision" => Kind::Float,
        "boolean" => Kind::Bool,
        "date" => Kind::Date,
        "timestamp_ntz" | "datetime" => Kind::Timestamp,
        "timestamp_ltz" | "timestamp_tz" => Kind::TimestampTz,
        "binary" | "varbinary" => Kind::Bytes,
        _ => Kind::Text,
    }
}

/// One value of the SQL API's `jsonv2` result format.
pub(super) fn value(kind: Kind, ty: &str, v: &Json) -> Result<Value, ConnectorError> {
    let Some(s) = v.as_str() else {
        return Ok(Value::Null);
    };
    let bad = || src_err(format!("unexpected {ty} value {s:?}"));
    let epoch = |s: &str| -> Result<DateTime<Utc>, ConnectorError> {
        // "1700000000.123456789" (TIMESTAMP_TZ adds " <offset minutes + 1440>").
        let secs = s.split(' ').next().unwrap_or(s);
        let (whole, frac) = secs.split_once('.').unwrap_or((secs, "0"));
        let nanos: u32 = format!("{frac:0<9}")[..9].parse().map_err(|_| bad())?;
        DateTime::from_timestamp(whole.parse().map_err(|_| bad())?, nanos).ok_or_else(bad)
    };
    Ok(match kind {
        Kind::Int => s
            .parse()
            .map(Value::Int)
            .unwrap_or_else(|_| Value::Text(s.to_string())),
        Kind::Float => Value::Float(s.parse().map_err(|_| bad())?),
        Kind::Bool => Value::Bool(s.eq_ignore_ascii_case("true") || s == "1"),
        Kind::Date => {
            let days: i64 = s.parse().map_err(|_| bad())?;
            Value::Date(
                NaiveDate::from_ymd_opt(1970, 1, 1)
                    .and_then(|d| d.checked_add_signed(chrono::Duration::days(days)))
                    .ok_or_else(bad)?,
            )
        }
        Kind::Timestamp => Value::Timestamp(epoch(s)?.naive_utc()),
        Kind::TimestampTz => Value::TimestampTz(epoch(s)?),
        Kind::Bytes => Value::Bytes(hex::decode(s).map_err(|_| bad())?),
        Kind::Text => Value::Text(s.to_string()),
    })
}

/// The account identifier from the host (`myorg-myaccount.snowflakecomputing.com`).
fn account(host: &str) -> String {
    host.split('.').next().unwrap_or(host).to_ascii_uppercase()
}

/// An encrypted PKCS#8 key (`BEGIN ENCRYPTED PRIVATE KEY`, as `openssl pkcs8
/// -topk8 -v2 aes-256-cbc` writes) decrypted with its passphrase, as an
/// unencrypted PKCS#8 PEM. The passphrase is used once and never stored; the
/// key is then sealed like every connection secret (KI-044).
pub fn decrypt_private_key(pem: &str, passphrase: &str) -> Result<String, ConnectorError> {
    use pkcs8::der::Decode as _;
    use pkcs8::der::pem::PemLabel as _;
    use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey};
    let bad = || {
        ConnectorError::Connect(
            "The private key could not be decrypted: check the passphrase.".into(),
        )
    };
    let (label, der) = pkcs8::der::pem::decode_vec(pem.trim().as_bytes()).map_err(|_| bad())?;
    if label != pkcs8::EncryptedPrivateKeyInfo::PEM_LABEL {
        return Err(ConnectorError::Connect(
            "Expected an encrypted PKCS#8 key (BEGIN ENCRYPTED PRIVATE KEY).".into(),
        ));
    }
    let info = pkcs8::EncryptedPrivateKeyInfo::from_der(&der).map_err(|_| bad())?;
    let doc = info.decrypt(passphrase).map_err(|_| bad())?;
    let key = rsa::RsaPrivateKey::from_pkcs8_der(doc.as_bytes()).map_err(|_| bad())?;
    Ok(key
        .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
        .map_err(src_err)?
        .to_string())
}

/// `Authorization` value and token type for the connection's secret.
fn auth(src: &Source) -> Result<(String, &'static str), ConnectorError> {
    if !src.password.trim_start().starts_with("-----BEGIN") {
        return Ok((src.password.clone(), "PROGRAMMATIC_ACCESS_TOKEN"));
    }
    use base64::Engine as _;
    use rsa::pkcs8::{DecodePrivateKey, EncodePublicKey};
    use sha2::Digest;
    let key = rsa::RsaPrivateKey::from_pkcs8_pem(src.password.trim()).map_err(|_| {
        ConnectorError::Connect(
            "The private key must be a PKCS#8 PEM key (BEGIN PRIVATE KEY); give the passphrase of an encrypted one.".into(),
        )
    })?;
    let der = key.to_public_key().to_public_key_der().map_err(src_err)?;
    let fingerprint =
        base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(der.as_bytes()));
    let qualified = format!(
        "{}.{}",
        account(&src.host),
        src.username.to_ascii_uppercase()
    );
    let now = Utc::now().timestamp();
    let claims = json!({ "iss": format!("{qualified}.SHA256:{fingerprint}"), "sub": qualified, "iat": now, "exp": now + 3000 });
    let enc =
        jsonwebtoken::EncodingKey::from_rsa_pem(src.password.trim().as_bytes()).map_err(src_err)?;
    let jwt = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &enc,
    )
    .map_err(src_err)?;
    Ok((jwt, "KEYPAIR_JWT"))
}

struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
    token_type: &'static str,
}

impl Client {
    /// Connects only to the address the policy checked, by host name (TLS is verified).
    fn new(src: &Source, t: &Target, timeout: Duration) -> Result<Self, ConnectorError> {
        if src.tls == Tls::Disable {
            return Err(ConnectorError::NotAllowed(
                "Snowflake is always reached over TLS.".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .resolve(&src.host, t.addr)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(src.tls == Tls::Require)
            .connect_timeout(Duration::from_secs(15))
            .timeout(timeout)
            .build()
            .map_err(|e| ConnectorError::Connect(e.to_string()))?;
        let (token, token_type) = auth(src)?;
        Ok(Self {
            http,
            base: format!("https://{}:{}", src.host, t.addr.port()),
            token,
            token_type,
        })
    }

    #[cfg(test)]
    fn plain(base: &str, token: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            base: base.to_string(),
            token: token.to_string(),
            token_type: "PROGRAMMATIC_ACCESS_TOKEN",
        }
    }

    fn req(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        r.bearer_auth(&self.token)
            .header("X-Snowflake-Authorization-Token-Type", self.token_type)
            .header("accept", "application/json")
            .header("user-agent", "rdl-connector/1.0")
    }

    async fn json(
        &self,
        r: reqwest::RequestBuilder,
    ) -> Result<(reqwest::StatusCode, Json), ConnectorError> {
        let res = self.req(r).send().await.map_err(|e| {
            ConnectorError::Connect(format!("Could not reach Snowflake: {}", e.without_url()))
        })?;
        let status = res.status();
        let gz = res
            .headers()
            .get("content-encoding")
            .is_some_and(|v| v == "gzip");
        let bytes = res.bytes().await.map_err(|e| src_err(e.without_url()))?;
        let bytes = if gz {
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&bytes[..]), &mut out)
                .map_err(src_err)?;
            out
        } else {
            bytes.to_vec()
        };
        let v: Json = serde_json::from_slice(&bytes).unwrap_or(Json::Null);
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ConnectorError::Connect(format!(
                "Snowflake refused the sign-in: {}",
                v["message"]
                    .as_str()
                    .unwrap_or("check the user, key or token")
            )));
        }
        if !status.is_success() {
            return Err(src_err(format!(
                "Snowflake: {}",
                v["message"].as_str().unwrap_or(status.as_str())
            )));
        }
        Ok((status, v))
    }

    /// Run one statement; returns the first response (metadata and partition 0) and the handle.
    async fn run(
        &self,
        src: &Source,
        sql: &str,
        bindings: Json,
        timeout: Duration,
    ) -> Result<Json, ConnectorError> {
        let mut body = json!({
            "statement": sql,
            "timeout": timeout.as_secs().clamp(1, 3600),
            "database": src.database,
            "warehouse": src.warehouse,
            "bindings": bindings,
        });
        if !src.role_name.is_empty() {
            body["role"] = json!(src.role_name);
        }
        let url = format!(
            "{}/api/v2/statements?requestId={}",
            self.base,
            uuid::Uuid::now_v7()
        );
        let (mut status, mut v) = self.json(self.http.post(&url).json(&body)).await?;
        // 202: still running; poll its handle.
        let started = std::time::Instant::now();
        while status == reqwest::StatusCode::ACCEPTED {
            if started.elapsed() > timeout {
                return Err(src_err(
                    "The query took longer than this deployment allows.",
                ));
            }
            let handle = v["statementHandle"]
                .as_str()
                .ok_or_else(|| src_err("no statement handle"))?
                .to_string();
            tokio::time::sleep(Duration::from_millis(500)).await;
            (status, v) = self
                .json(
                    self.http
                        .get(format!("{}/api/v2/statements/{handle}", self.base)),
                )
                .await?;
        }
        Ok(v)
    }

    async fn partition(&self, handle: &str, n: usize) -> Result<Vec<Json>, ConnectorError> {
        let (_, v) = self
            .json(self.http.get(format!(
                "{}/api/v2/statements/{handle}?partition={n}",
                self.base
            )))
            .await?;
        Ok(v["data"].as_array().cloned().unwrap_or_default())
    }
}

pub(super) async fn list_tables(
    src: &Source,
    t: &Target,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    list_via(&Client::new(src, t, timeout)?, src, timeout).await
}

async fn list_via(
    c: &Client,
    src: &Source,
    timeout: Duration,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let db = quote(&src.database, '"', '"');
    let sql = format!(
        "SELECT table_schema, table_name, column_name, data_type FROM {db}.information_schema.columns \
         WHERE table_schema <> 'INFORMATION_SCHEMA' ORDER BY table_schema, table_name, ordinal_position"
    );
    let rows = all_rows(c, &c.run(src, &sql, json!({}), timeout).await?).await?;
    let rows = rows
        .into_iter()
        .map(|r| {
            let s = |i: usize| r[i].as_str().unwrap_or_default().to_string();
            (s(0), s(1), s(2), s(3))
        })
        .collect();
    Ok(group(rows, |ty| kind(ty, Some(0))))
}

async fn all_rows(c: &Client, first: &Json) -> Result<Vec<Json>, ConnectorError> {
    let mut rows = first["data"].as_array().cloned().unwrap_or_default();
    let parts = first["resultSetMetaData"]["partitionInfo"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(1);
    if parts > 1 {
        let handle = first["statementHandle"]
            .as_str()
            .ok_or_else(|| src_err("no statement handle"))?;
        for n in 1..parts {
            rows.extend(c.partition(handle, n).await?);
        }
    }
    Ok(rows)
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
    export_via(
        &Client::new(src, t, limits.timeout)?,
        src,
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
    src: &Source,
    schema: &str,
    table: &str,
    cursor: Option<&Cursor>,
    limits: Limits,
    out: &Path,
) -> Result<Exported, ConnectorError> {
    let db = quote(&src.database, '"', '"');
    // Column names and types first, so the cursor column can be checked.
    let meta = c
        .run(
            src,
            &format!("SELECT column_name, data_type, numeric_scale FROM {db}.information_schema.columns WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position"),
            json!({ "1": { "type": "TEXT", "value": schema }, "2": { "type": "TEXT", "value": table } }),
            limits.timeout,
        )
        .await?;
    let cols: Vec<super::Col> = all_rows(c, &meta)
        .await?
        .into_iter()
        .map(|r| {
            let ty = r[1].as_str().unwrap_or_default().to_string();
            let scale = r[2].as_str().and_then(|s| s.parse().ok());
            super::Col {
                name: r[0].as_str().unwrap_or_default().to_string(),
                kind: kind(&ty, scale),
                source_type: ty,
            }
        })
        .collect();
    let cursor_col = pick(&cols, cursor)?;
    let list = cols
        .iter()
        .map(|c| quote(&c.name, '"', '"'))
        .collect::<Vec<_>>()
        .join(", ");
    let from = format!(
        "{db}.{}.{}",
        quote(schema, '"', '"'),
        quote(table, '"', '"')
    );
    let (sql, bindings) = match (cursor_col, cursor.and_then(|c| c.after.as_deref())) {
        (Some(col), Some(after)) => {
            parse_cursor(col.kind, after)?; // a saved position that no longer fits is an error, not a full re-read
            let q = quote(&col.name, '"', '"');
            let ty = match col.kind {
                Kind::Int => "FIXED",
                Kind::Date => "DATE",
                Kind::Timestamp => "TIMESTAMP_NTZ",
                _ => "TIMESTAMP_TZ",
            };
            (
                format!("SELECT {list} FROM {from} WHERE {q} > ? ORDER BY {q}"),
                json!({ "1": { "type": ty, "value": after } }),
            )
        }
        (Some(col), None) => (
            format!(
                "SELECT {list} FROM {from} ORDER BY {}",
                quote(&col.name, '"', '"')
            ),
            json!({}),
        ),
        (None, _) => (format!("SELECT {list} FROM {from}"), json!({})),
    };
    let first = c.run(src, &sql, bindings, limits.timeout).await?;
    let row_type: Vec<(Kind, String)> = first["resultSetMetaData"]["rowType"]
        .as_array()
        .ok_or_else(|| src_err("no result metadata"))?
        .iter()
        .map(|t| {
            let ty = t["type"].as_str().unwrap_or("text").to_string();
            (kind(&ty, t["scale"].as_i64()), ty)
        })
        .collect();
    let mut sink = Sink::create(
        out,
        cols.iter()
            .zip(&row_type)
            .map(|(c, (k, _))| Column {
                name: c.name.clone(),
                kind: *k,
            })
            .collect(),
        limits.max_rows,
        limits.max_bytes,
    )?;
    let cursor_idx = cursor_col.and_then(|c| cols.iter().position(|x| x.name == c.name));
    let mut max = MaxCursor::default();
    let handle = first["statementHandle"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let parts = first["resultSetMetaData"]["partitionInfo"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(1);
    for n in 0..parts.max(1) {
        let data = if n == 0 {
            first["data"].as_array().cloned().unwrap_or_default()
        } else {
            c.partition(&handle, n).await?
        };
        for row in data {
            let row = row
                .as_array()
                .ok_or_else(|| src_err("a result row is not a list"))?;
            let vals = row_type
                .iter()
                .zip(row)
                .map(|((k, ty), v)| value(*k, ty, v))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(i) = cursor_idx {
                max.see(&vals[i]);
            }
            sink.push_row(vals)?;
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
    let c = Client::new(src, t, timeout)?;
    let list = std::iter::once("COUNT(*)".to_string())
        .chain(
            cols.iter()
                .map(|x| format!("COUNT({})", quote(x, '"', '"'))),
        )
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {list} FROM {}.{}.{}",
        quote(&src.database, '"', '"'),
        quote(schema, '"', '"'),
        quote(table, '"', '"')
    );
    let v = c.run(src, &sql, json!({}), timeout).await?;
    v["data"][0]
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

    #[test]
    fn values_of_each_type() {
        let v =
            |ty: &str, scale: Option<i64>, s: &str| value(kind(ty, scale), ty, &json!(s)).unwrap();
        assert_eq!(v("fixed", Some(0), "42"), Value::Int(42));
        assert_eq!(
            v("fixed", Some(0), "123456789012345678901234567890"),
            Value::Text("123456789012345678901234567890".into())
        );
        assert_eq!(v("fixed", Some(2), "71.50"), Value::Text("71.50".into()));
        assert_eq!(v("real", None, "1.5"), Value::Float(1.5));
        assert_eq!(v("boolean", None, "true"), Value::Bool(true));
        assert_eq!(
            v("date", None, "19723"),
            Value::Date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        );
        assert_eq!(
            v("timestamp_ntz", None, "1704067200.500000000"),
            Value::Timestamp(
                NaiveDate::from_ymd_opt(2024, 1, 1)
                    .unwrap()
                    .and_hms_milli_opt(0, 0, 0, 500)
                    .unwrap()
            )
        );
        // TIMESTAMP_TZ: the instant is the epoch part; the offset (minutes + 1440) is dropped for UTC.
        assert_eq!(
            v("timestamp_tz", None, "1704067200.000000000 1770"),
            Value::TimestampTz(DateTime::from_timestamp(1704067200, 0).unwrap())
        );
        assert_eq!(v("binary", None, "cafe"), Value::Bytes(vec![0xca, 0xfe]));
        assert_eq!(value(Kind::Text, "text", &Json::Null).unwrap(), Value::Null);
        assert!(value(Kind::Date, "date", &json!("x")).is_err());
        assert_eq!(
            account("myorg-myacct.snowflakecomputing.com"),
            "MYORG-MYACCT"
        );
    }

    #[test]
    fn key_pair_tokens() {
        use rsa::pkcs8::EncodePrivateKey;
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).unwrap();
        let pem = key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string();
        let src = Source {
            kind: "snowflake".into(),
            host: "myorg-myacct.snowflakecomputing.com".into(),
            port: 443,
            database: "RESEARCH".into(),
            username: "loader".into(),
            password: pem,
            tls: Tls::VerifyFull,
            path: String::new(),
            oauth_scope: String::new(),
            warehouse: "WH".into(),
            role_name: String::new(),
            catalogs: None,
            agent: None,
        };
        let (jwt, kind) = auth(&src).unwrap();
        assert_eq!(kind, "KEYPAIR_JWT");
        let payload: Json = {
            use base64::Engine as _;
            let p = jwt.split('.').nth(1).unwrap();
            serde_json::from_slice(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(p)
                    .unwrap(),
            )
            .unwrap()
        };
        assert_eq!(payload["sub"], "MYORG-MYACCT.LOADER");
        assert!(
            payload["iss"]
                .as_str()
                .unwrap()
                .starts_with("MYORG-MYACCT.LOADER.SHA256:")
        );
        let pat = Source {
            password: "pat-123".into(),
            ..src.clone()
        };
        assert_eq!(
            auth(&pat).unwrap(),
            ("pat-123".to_string(), "PROGRAMMATIC_ACCESS_TOKEN")
        );
        let bad = Source {
            password:
                "-----BEGIN ENCRYPTED PRIVATE KEY-----\nxx\n-----END ENCRYPTED PRIVATE KEY-----"
                    .into(),
            ..src
        };
        assert!(auth(&bad).is_err());

        // KI-044: an encrypted key is decrypted with its passphrase, once.
        let encrypted = key
            .to_pkcs8_encrypted_pem(
                &mut rsa::rand_core::OsRng,
                "correct horse",
                rsa::pkcs8::LineEnding::LF,
            )
            .unwrap()
            .to_string();
        assert!(encrypted.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----"));
        let plain = decrypt_private_key(&encrypted, "correct horse").unwrap();
        assert!(plain.starts_with("-----BEGIN PRIVATE KEY-----"));
        let (jwt2, _) = auth(&Source {
            password: plain,
            ..pat.clone()
        })
        .unwrap();
        assert_eq!(jwt2.split('.').nth(1).map(|_| ()), Some(()));
        let e = decrypt_private_key(&encrypted, "wrong")
            .unwrap_err()
            .to_string();
        assert!(e.contains("passphrase"), "{e}");
        assert!(
            decrypt_private_key(&pat.password, "x").is_err(),
            "not a PEM"
        );
        let plain_pem = key
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string();
        assert!(
            decrypt_private_key(&plain_pem, "x")
                .unwrap_err()
                .to_string()
                .contains("encrypted PKCS#8")
        );
    }

    /// A stand-in for the SQL API: metadata, a SELECT that is still running
    /// once (202), and a second partition sent gzip-compressed.
    async fn fake() -> (String, std::sync::Arc<std::sync::Mutex<Vec<Json>>>) {
        use axum::extract::{Query, State};
        use axum::response::IntoResponse;
        type Seen = std::sync::Arc<std::sync::Mutex<Vec<Json>>>;
        let seen: Seen = Default::default();
        async fn post(
            State(seen): State<Seen>,
            headers: axum::http::HeaderMap,
            axum::Json(b): axum::Json<Json>,
        ) -> axum::response::Response {
            assert_eq!(headers["authorization"], "Bearer pat-1");
            assert_eq!(
                headers["x-snowflake-authorization-token-type"],
                "PROGRAMMATIC_ACCESS_TOKEN"
            );
            seen.lock().unwrap().push(b.clone());
            let sql = b["statement"].as_str().unwrap();
            if sql.contains("numeric_scale") {
                return axum::Json(json!({"resultSetMetaData": {"partitionInfo": [{}], "rowType": []}, "statementHandle": "m",
                    "data": [["ID", "NUMBER", "0"], ["NAME", "TEXT", null], ["SCORE", "NUMBER", "2"], ["SEEN", "TIMESTAMP_TZ", null], ["DAY", "DATE", null]]})).into_response();
            }
            if sql.contains("information_schema.columns") {
                return axum::Json(json!({"resultSetMetaData": {"partitionInfo": [{}]}, "statementHandle": "l",
                    "data": [["PUBLIC", "VISITS", "ID", "NUMBER"], ["PUBLIC", "VISITS", "SEEN", "TIMESTAMP_TZ"], ["RAW", "NOTES", "BODY", "TEXT"]]})).into_response();
            }
            (
                axum::http::StatusCode::ACCEPTED,
                axum::Json(json!({"statementHandle": "q1", "message": "running"})),
            )
                .into_response()
        }
        async fn get(
            axum::extract::Path(h): axum::extract::Path<String>,
            Query(q): Query<std::collections::HashMap<String, String>>,
        ) -> axum::response::Response {
            assert_eq!(h, "q1");
            let meta = json!({"partitionInfo": [{"rowCount": 2}, {"rowCount": 1}], "rowType": [
                {"name": "ID", "type": "fixed", "scale": 0}, {"name": "NAME", "type": "text"}, {"name": "SCORE", "type": "fixed", "scale": 2},
                {"name": "SEEN", "type": "timestamp_tz"}, {"name": "DAY", "type": "date"}]});
            match q.get("partition").map(String::as_str) {
                None => axum::Json(json!({"resultSetMetaData": meta, "statementHandle": "q1",
                    "data": [["1", "Ana", "71.50", "1704067200.000000000 1440", "19723"], ["2", null, "8.00", "1704070800.250000000 1500", "19724"]]})).into_response(),
                Some("1") => {
                    let body = json!({"data": [["5", "Eve", "9.10", "1704074400.000000000 1440", null]]}).to_string();
                    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                    std::io::Write::write_all(&mut gz, body.as_bytes()).unwrap();
                    ([("content-encoding", "gzip"), ("content-type", "application/json")], gz.finish().unwrap()).into_response()
                }
                other => panic!("unexpected partition {other:?}"),
            }
        }
        let app = axum::Router::new()
            .route("/api/v2/statements", axum::routing::post(post))
            .route("/api/v2/statements/{h}", axum::routing::get(get))
            .with_state(seen.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, seen)
    }

    fn src() -> Source {
        Source {
            kind: "snowflake".into(),
            host: "acct.snowflakecomputing.com".into(),
            port: 443,
            database: "RESEARCH".into(),
            username: "loader".into(),
            password: "pat-1".into(),
            tls: Tls::VerifyFull,
            path: String::new(),
            oauth_scope: String::new(),
            warehouse: "WH_XS".into(),
            role_name: "READER".into(),
            catalogs: None,
            agent: None,
        }
    }

    #[tokio::test]
    async fn lists_and_exports_through_the_sql_api() {
        let (url, seen) = fake().await;
        let c = Client::plain(&url, "pat-1");
        let limits = Limits {
            max_rows: 100,
            max_bytes: 1 << 20,
            timeout: Duration::from_secs(20),
        };

        let tables = list_via(&c, &src(), limits.timeout).await.unwrap();
        assert_eq!(
            tables
                .iter()
                .map(|t| format!("{}.{}", t.schema, t.name))
                .collect::<Vec<_>>(),
            ["PUBLIC.VISITS", "RAW.NOTES"]
        );
        assert!(
            tables[0].columns.iter().all(|c| c.cursor),
            "number and timestamp columns can be cursors"
        );

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        let cur = Cursor {
            column: "ID".into(),
            after: Some("0".into()),
        };
        let e = export_via(&c, &src(), "PUBLIC", "VISITS", Some(&cur), limits, &out)
            .await
            .unwrap();
        assert_eq!((e.rows, e.max_cursor.as_deref()), (3, Some("5")));

        // The request: warehouse, role, database, and the cursor as a typed binding.
        let bodies = seen.lock().unwrap().clone();
        let select = bodies
            .iter()
            .find(|b| {
                b["statement"]
                    .as_str()
                    .unwrap()
                    .starts_with("SELECT \"ID\"")
            })
            .unwrap();
        assert_eq!(
            (
                select["warehouse"].as_str(),
                select["role"].as_str(),
                select["database"].as_str()
            ),
            (Some("WH_XS"), Some("READER"), Some("RESEARCH"))
        );
        assert!(
            select["statement"]
                .as_str()
                .unwrap()
                .contains("WHERE \"ID\" > ? ORDER BY \"ID\"")
        );
        assert_eq!(
            select["bindings"]["1"],
            json!({"type": "FIXED", "value": "0"})
        );

        // The file: types kept, decimals exact as text, time zones to UTC.
        use arrow::array::Array;
        let r = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(
            std::fs::File::open(&out).unwrap(),
        )
        .unwrap()
        .build()
        .unwrap();
        let b = r.map(|b| b.unwrap()).collect::<Vec<_>>();
        let b = arrow::compute::concat_batches(&b[0].schema(), &b).unwrap();
        let col = |n: &str| b.column_by_name(n).unwrap().clone();
        let s =
            |n: &str, i: usize| arrow::util::display::array_value_to_string(&col(n), i).unwrap();
        assert_eq!(
            b.schema().field_with_name("ID").unwrap().data_type(),
            &arrow::datatypes::DataType::Int64
        );
        assert_eq!(
            (s("ID", 2), s("NAME", 0), s("SCORE", 0), s("DAY", 0)),
            (
                "5".into(),
                "Ana".into(),
                "71.50".into(),
                "2024-01-01".into()
            )
        );
        assert!(col("NAME").is_null(1) && col("DAY").is_null(2));
        assert!(
            s("SEEN", 1).starts_with("2024-01-01T01:00:00.250"),
            "{}",
            s("SEEN", 1)
        );
    }
}
