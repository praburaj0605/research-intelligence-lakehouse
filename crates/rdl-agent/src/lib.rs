//! On-premises connector agent (EN-1.4, TD-064).
//!
//! Runs inside an institution's network, next to its databases. It holds the
//! database credentials itself and only makes outgoing HTTPS calls to the
//! platform, with its own token:
//!
//! 1. `PUT /agent/v1/sources` — the tables each configured source can read
//!    (at start, then hourly), so researchers can pick tables;
//! 2. `POST /agent/v1/tasks/claim` — the next export an import asked for;
//! 3. it exports the table with the platform's own connectors (read-only
//!    session, typed Parquet, row and byte limits from the task), uploads the
//!    file in parts and calls `complete` — or `fail`, with the reason.
//!
//! Each source's `name` must equal the name of its connection in the platform.

use anyhow::{Context, bail};
use rdl_ingest::connectors::{
    Cursor, Limits, Source, SourceTable, Tls, export, list_tables, safety,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncReadExt;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The agent's configuration file (JSON). Passwords are never in it: each
/// source names an environment variable or a file that holds its password.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The platform's address, e.g. `https://rdl.example.org`.
    pub server: String,
    /// File holding the agent token; or set `RDL_AGENT_TOKEN`.
    #[serde(default)]
    pub token_file: Option<PathBuf>,
    /// Private networks the databases are in (CIDR), e.g. `10.20.0.0/16`.
    /// Public addresses are always allowed; other private ones are refused.
    #[serde(default)]
    pub allowed_networks: Vec<String>,
    /// Allow sources with `tls = disable`.
    #[serde(default)]
    pub allow_plaintext: bool,
    #[serde(default = "default_poll")]
    pub poll_seconds: u64,
    #[serde(default = "default_report")]
    pub report_minutes: u64,
    pub sources: Vec<SourceConfig>,
}

fn default_poll() -> u64 {
    10
}
fn default_report() -> u64 {
    60
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    /// The connection's name in the platform.
    pub name: String,
    /// `postgres`, `mysql`, `sqlserver` or `oracle` (an agent built with the `oracle` feature).
    pub kind: String,
    pub host: String,
    pub port: u16,
    /// The database; for Oracle, the service name.
    pub database: String,
    pub username: String,
    #[serde(default)]
    pub password_env: Option<String>,
    #[serde(default)]
    pub password_file: Option<PathBuf>,
    /// `verify_full` (default), `require` or `disable`.
    #[serde(default)]
    pub tls: Option<String>,
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        serde_json::from_str(&text)
            .with_context(|| format!("{} is not a valid agent configuration", path.display()))
    }

    fn token(&self) -> anyhow::Result<String> {
        let t = match (&self.token_file, std::env::var("RDL_AGENT_TOKEN")) {
            (_, Ok(t)) if !t.trim().is_empty() => t,
            (Some(f), _) => {
                std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display()))?
            }
            _ => bail!("set RDL_AGENT_TOKEN or token_file"),
        };
        let t = t.trim().to_string();
        if !t.starts_with("rdl_agent_") {
            bail!("the token does not look like an agent token (rdl_agent_…)");
        }
        Ok(t)
    }
}

/// HTTPS only, except to this machine (tests, or a local proxy).
fn check_server(url: &str) -> anyhow::Result<reqwest::Url> {
    let u = reqwest::Url::parse(url.trim_end_matches('/')).context("server is not a URL")?;
    let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if u.scheme() != "https" && !(u.scheme() == "http" && local) {
        bail!("server must be an https:// address");
    }
    Ok(u)
}

/// `path` after the server address, keeping any prefix it has (`https://host/api`).
fn join(server: &reqwest::Url, path: &str) -> anyhow::Result<reqwest::Url> {
    Ok(reqwest::Url::parse(&format!(
        "{}{path}",
        server.as_str().trim_end_matches('/')
    ))?)
}

fn source(c: &SourceConfig) -> anyhow::Result<Source> {
    if !["postgres", "mysql", "sqlserver", "oracle"].contains(&c.kind.as_str()) {
        bail!("source {:?}: unsupported kind {:?}", c.name, c.kind);
    }
    if cfg!(not(feature = "oracle")) && c.kind == "oracle" {
        bail!(
            "source {:?}: this agent was built without Oracle support",
            c.name
        );
    }
    let password = match (&c.password_env, &c.password_file) {
        (Some(v), None) => {
            std::env::var(v).with_context(|| format!("source {:?}: {v} is not set", c.name))?
        }
        (None, Some(f)) => std::fs::read_to_string(f)
            .with_context(|| format!("source {:?}: reading {}", c.name, f.display()))?
            .trim_end_matches(['\r', '\n'])
            .to_string(),
        _ => bail!(
            "source {:?}: set exactly one of password_env and password_file",
            c.name
        ),
    };
    let tls = Tls::parse(c.tls.as_deref().unwrap_or("verify_full"))
        .with_context(|| format!("source {:?}: bad tls", c.name))?;
    Ok(Source {
        kind: c.kind.clone(),
        host: c.host.clone(),
        port: c.port,
        database: c.database.clone(),
        username: c.username.clone(),
        password,
        tls,
        path: String::new(),
        oauth_scope: String::new(),
        warehouse: String::new(),
        role_name: String::new(),
        catalogs: None,
        agent: None,
    })
}

/// An export the platform asked for.
#[derive(Debug, Clone, Deserialize)]
pub struct Task {
    pub id: uuid::Uuid,
    pub source: String,
    pub schema: String,
    pub table: String,
    pub cursor_column: Option<String>,
    pub after: Option<String>,
    pub max_rows: u64,
    pub max_bytes: u64,
    pub timeout_secs: u64,
    pub part_bytes: usize,
}

#[derive(Serialize)]
struct Report<'a> {
    sources: Vec<ReportedSource<'a>>,
}
#[derive(Serialize)]
struct ReportedSource<'a> {
    name: &'a str,
    tables: Vec<SourceTable>,
}

#[derive(Debug, Deserialize)]
pub struct Reported {
    pub matched: Vec<String>,
    pub unknown: Vec<String>,
}

/// What one poll did.
#[derive(Debug, PartialEq, Eq)]
pub enum Polled {
    Idle,
    Exported { rows: u64 },
    Failed(String),
}

pub struct Agent {
    server: reqwest::Url,
    token: String,
    http: reqwest::Client,
    policy: safety::Policy,
    sources: BTreeMap<String, Source>,
    pub poll: Duration,
    pub report_every: Duration,
}

impl Agent {
    pub fn new(cfg: &Config) -> anyhow::Result<Self> {
        let server = check_server(&cfg.server)?;
        let token = cfg.token()?;
        let allowed_networks = cfg
            .allowed_networks
            .iter()
            .map(|n| safety::Network::parse(n).map_err(anyhow::Error::msg))
            .collect::<anyhow::Result<_>>()?;
        let mut sources = BTreeMap::new();
        for c in &cfg.sources {
            if sources.insert(c.name.clone(), source(c)?).is_some() {
                bail!("two sources are named {:?}", c.name);
            }
        }
        if sources.is_empty() {
            bail!("the configuration has no sources");
        }
        let http = reqwest::Client::builder()
            .user_agent(format!("rdl-agent/{VERSION}"))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            server,
            token,
            http,
            policy: safety::Policy {
                allowed_hosts: vec![],
                allowed_networks,
                allow_plaintext: cfg.allow_plaintext,
            },
            sources,
            poll: Duration::from_secs(cfg.poll_seconds.clamp(2, 3600)),
            report_every: Duration::from_secs(cfg.report_minutes.clamp(1, 24 * 60) * 60),
        })
    }

    fn url(&self, path: &str) -> anyhow::Result<reqwest::Url> {
        join(&self.server, path)
    }

    fn req(&self, method: reqwest::Method, path: &str) -> anyhow::Result<reqwest::RequestBuilder> {
        Ok(self
            .http
            .request(method, self.url(path)?)
            .bearer_auth(&self.token)
            .header("x-rdl-agent-version", VERSION))
    }

    async fn send(rb: reqwest::RequestBuilder) -> anyhow::Result<reqwest::Response> {
        let r = rb.send().await.context("could not reach the platform")?;
        if r.status().is_success() {
            return Ok(r);
        }
        let status = r.status();
        let body: serde_json::Value = r.json().await.unwrap_or_default();
        let msg = body["error"]["message"]
            .as_str()
            .or(body["message"].as_str())
            .unwrap_or("")
            .to_string();
        bail!("the platform answered {status}: {msg}")
    }

    /// List every source's tables and report them. Sources that cannot be
    /// read are left out (the platform keeps their last report) and logged.
    pub async fn report(&self) -> anyhow::Result<Reported> {
        let mut sources = Vec::new();
        for (name, src) in &self.sources {
            match list_tables(src, &self.policy, Duration::from_secs(60)).await {
                Ok(tables) => sources.push(ReportedSource { name, tables }),
                Err(e) => tracing::warn!(source = %name, error = %e, "could not list tables"),
            }
        }
        let r: Reported = Self::send(
            self.req(reqwest::Method::PUT, "/agent/v1/sources")?
                .json(&Report { sources }),
        )
        .await?
        .json()
        .await?;
        for n in &r.unknown {
            tracing::warn!(source = %n, "the platform has no connection of this name through this agent");
        }
        Ok(r)
    }

    /// Claim one task and run it to the end.
    pub async fn poll_once(&self) -> anyhow::Result<Polled> {
        let r = Self::send(self.req(reqwest::Method::POST, "/agent/v1/tasks/claim")?).await?;
        if r.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(Polled::Idle);
        }
        let task: Task = r
            .json()
            .await
            .context("the platform sent a task this agent does not understand")?;
        tracing::info!(task = %task.id, source = %task.source, table = %format!("{}.{}", task.schema, task.table), "export started");
        match self.run(&task).await {
            Ok(rows) => {
                tracing::info!(task = %task.id, rows, "export uploaded");
                Ok(Polled::Exported { rows })
            }
            Err(e) => {
                let msg = format!("{e:#}");
                tracing::warn!(task = %task.id, error = %msg, "export failed");
                let body = serde_json::json!({ "message": msg });
                if let Err(e) = Self::send(
                    self.req(
                        reqwest::Method::POST,
                        &format!("/agent/v1/tasks/{}/fail", task.id),
                    )?
                    .json(&body),
                )
                .await
                {
                    tracing::warn!(task = %task.id, error = %e, "could not report the failure; the platform will expire the task");
                }
                Ok(Polled::Failed(msg))
            }
        }
    }

    async fn run(&self, t: &Task) -> anyhow::Result<u64> {
        let src = self
            .sources
            .get(&t.source)
            .with_context(|| format!("this agent has no source named {:?}", t.source))?;
        let limits = Limits {
            max_rows: t.max_rows,
            max_bytes: t.max_bytes,
            timeout: Duration::from_secs(t.timeout_secs.max(1)),
        };
        let cursor = t.cursor_column.as_ref().map(|c| Cursor {
            column: c.clone(),
            after: t.after.clone(),
        });
        let dir = tempfile::tempdir().context("no scratch directory")?;
        let path = dir.path().join("export.parquet");
        let exported = export(
            src,
            &self.policy,
            &t.schema,
            &t.table,
            cursor.as_ref(),
            limits,
            &path,
        )
        .await
        .map_err(anyhow::Error::msg)?;
        let (mut parts, mut size) = (0u32, 0u64);
        if exported.rows > 0 {
            let part_bytes = t.part_bytes.clamp(1 << 20, 64 << 20);
            let mut f = tokio::fs::File::open(&path).await?;
            loop {
                let mut buf = Vec::with_capacity(part_bytes);
                (&mut f)
                    .take(part_bytes as u64)
                    .read_to_end(&mut buf)
                    .await?;
                if buf.is_empty() {
                    break;
                }
                parts += 1;
                size += buf.len() as u64;
                let path = format!("/agent/v1/tasks/{}/parts/{parts}", t.id);
                // A part is retried once: uploads replace the earlier copy.
                let mut tries = 0;
                loop {
                    let rb = self
                        .req(reqwest::Method::PUT, &path)?
                        .header("content-type", "application/octet-stream")
                        .body(buf.clone());
                    match Self::send(rb).await {
                        Ok(_) => break,
                        Err(e) if tries == 0 => {
                            tries += 1;
                            tracing::warn!(error = %e, part = parts, "upload failed; retrying");
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        let done = serde_json::json!({ "parts": parts, "size": size, "rows": exported.rows, "max_cursor": exported.max_cursor });
        Self::send(
            self.req(
                reqwest::Method::POST,
                &format!("/agent/v1/tasks/{}/complete", t.id),
            )?
            .json(&done),
        )
        .await?;
        Ok(exported.rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_must_use_https_except_locally() {
        assert!(check_server("https://rdl.example.org").is_ok());
        assert!(check_server("http://rdl.example.org").is_err());
        assert!(check_server("http://127.0.0.1:8080").is_ok());
        assert!(check_server("ftp://rdl.example.org").is_err());
        let u = check_server("https://rdl.example.org/api/").unwrap();
        assert_eq!(
            join(&u, "/agent/v1/sources").unwrap().as_str(),
            "https://rdl.example.org/api/agent/v1/sources"
        );
        let u = check_server("http://127.0.0.1:8080").unwrap();
        assert_eq!(
            join(&u, "/agent/v1/tasks/claim").unwrap().as_str(),
            "http://127.0.0.1:8080/agent/v1/tasks/claim"
        );
    }

    #[test]
    fn configs_keep_passwords_out_and_names_unique() {
        let base = serde_json::json!({
            "server": "https://rdl.example.org",
            "sources": [{ "name": "Warehouse", "kind": "postgres", "host": "db", "port": 5432,
                          "database": "dw", "username": "reader", "password_env": "RDL_AGENT_TEST_PW" }]
        });
        let mut with_password = base.clone();
        with_password["sources"][0]["password"] = "hunter2".into();
        assert!(
            serde_json::from_value::<Config>(with_password).is_err(),
            "an inline password is refused"
        );

        let cfg: Config = serde_json::from_value(base.clone()).unwrap();
        let s = source(&SourceConfig {
            password_env: Some("RDL_AGENT_TEST_PW_UNSET".into()),
            ..cfg.sources[0].clone()
        });
        assert!(s.is_err(), "a missing password variable is an error");
        let s = source(&SourceConfig {
            password_env: None,
            ..cfg.sources[0].clone()
        });
        assert!(s.is_err(), "a source needs a password variable or file");

        let mut wrong_kind = base;
        wrong_kind["sources"][0]["kind"] = "snowflake".into();
        let c: Config = serde_json::from_value(wrong_kind).unwrap();
        assert!(source(&c.sources[0]).is_err());
    }
}
