//! Layered configuration: defaults < config/api.toml < RDL_* environment
//! variables (`__` separates nested keys, e.g. RDL_AUTH__ISSUER). Secrets come
//! from the environment or the deployment's secret mechanism, never from
//! committed files.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Dev,
    Test,
    Staging,
    Production,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageBackend {
    Memory,
    Local,
    S3,
    /// Azure Blob Storage / ADLS Gen2 (EN-3.1).
    Azure,
    /// Google Cloud Storage (EN-3.2).
    Gcs,
}

#[derive(Clone, Deserialize)]
pub struct StorageSettings {
    pub backend: StorageBackend,
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub s3_endpoint: Option<String>,
    #[serde(default)]
    pub s3_region: Option<String>,
    #[serde(default)]
    pub s3_bucket: Option<String>,
    #[serde(default)]
    pub s3_access_key: Option<String>,
    #[serde(default)]
    pub s3_secret_key: Option<String>,
    #[serde(default)]
    pub s3_allow_http: bool,
    #[serde(default)]
    pub azure_account: Option<String>,
    #[serde(default)]
    pub azure_container: Option<String>,
    /// Unset = workload or managed identity.
    #[serde(default)]
    pub azure_access_key: Option<String>,
    #[serde(default)]
    pub gcs_bucket: Option<String>,
    /// Service account key JSON (`…_FILE`); unset = workload identity.
    #[serde(default)]
    pub gcs_service_account_key: Option<String>,
    /// Largest accepted upload (whole file).
    pub max_upload_bytes: u64,
}

impl std::fmt::Debug for StorageSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageSettings")
            .field("backend", &self.backend)
            .field("local_path", &self.local_path)
            .field("s3_endpoint", &self.s3_endpoint)
            .field("s3_bucket", &self.s3_bucket)
            .field(
                "s3_access_key",
                &self.s3_access_key.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "s3_secret_key",
                &self.s3_secret_key.as_ref().map(|_| "<redacted>"),
            )
            .field("azure_account", &self.azure_account)
            .field("azure_container", &self.azure_container)
            .field(
                "azure_access_key",
                &self.azure_access_key.as_ref().map(|_| "<redacted>"),
            )
            .field("gcs_bucket", &self.gcs_bucket)
            .field(
                "gcs_service_account_key",
                &self.gcs_service_account_key.as_ref().map(|_| "<redacted>"),
            )
            .field("max_upload_bytes", &self.max_upload_bytes)
            .finish()
    }
}

impl StorageSettings {
    pub fn memory() -> Self {
        Self {
            backend: StorageBackend::Memory,
            local_path: None,
            s3_endpoint: None,
            s3_region: None,
            s3_bucket: None,
            s3_access_key: None,
            s3_secret_key: None,
            s3_allow_http: false,
            azure_account: None,
            azure_container: None,
            azure_access_key: None,
            gcs_bucket: None,
            gcs_service_account_key: None,
            max_upload_bytes: 2 * 1024 * 1024 * 1024,
        }
    }

    pub fn build(&self) -> anyhow::Result<rdl_storage::Storage> {
        let req = |v: &Option<String>, n: &str| {
            v.clone()
                .ok_or_else(|| anyhow::anyhow!("storage.{n} required"))
        };
        Ok(match self.backend {
            StorageBackend::Memory => rdl_storage::Storage::memory(),
            StorageBackend::Local => {
                let p = self
                    .local_path
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("storage.local_path required"))?;
                rdl_storage::Storage::local(std::path::Path::new(p))?
            }
            StorageBackend::S3 => {
                if self.s3_access_key.is_some() != self.s3_secret_key.is_some() {
                    anyhow::bail!(
                        "storage.s3_access_key and s3_secret_key go together; leave both unset to use the platform identity"
                    );
                }
                rdl_storage::Storage::s3(&rdl_storage::S3Config {
                    endpoint: req(&self.s3_endpoint, "s3_endpoint")?,
                    region: self.s3_region.clone().unwrap_or_else(|| "us-east-1".into()),
                    bucket: req(&self.s3_bucket, "s3_bucket")?,
                    access_key: self.s3_access_key.clone(),
                    secret_key: self.s3_secret_key.clone(),
                    allow_http: self.s3_allow_http,
                })?
            }
            StorageBackend::Azure => rdl_storage::Storage::azure(&rdl_storage::AzureConfig {
                account: req(&self.azure_account, "azure_account")?,
                container: req(&self.azure_container, "azure_container")?,
                access_key: self.azure_access_key.clone(),
            })?,
            StorageBackend::Gcs => rdl_storage::Storage::gcs(&rdl_storage::GcsConfig {
                bucket: req(&self.gcs_bucket, "gcs_bucket")?,
                service_account_key: self.gcs_service_account_key.clone(),
            })?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScannerMode {
    /// No malware scanning. Only allowed when RDL_ENV is dev or test.
    Disabled,
    Clamd,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScannerSettings {
    pub mode: ScannerMode,
    #[serde(default)]
    pub clamd_addr: Option<String>,
    pub timeout_secs: u64,
}

impl ScannerSettings {
    pub fn build(&self) -> anyhow::Result<std::sync::Arc<dyn rdl_ingest::scan::Scanner>> {
        Ok(match self.mode {
            ScannerMode::Disabled => std::sync::Arc::new(rdl_ingest::scan::DisabledScanner),
            ScannerMode::Clamd => {
                let addr = self
                    .clamd_addr
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("scanner.clamd_addr required"))?;
                std::sync::Arc::new(rdl_ingest::scan::ClamdScanner::new(
                    addr,
                    std::time::Duration::from_secs(self.timeout_secs),
                ))
            }
        })
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub env: Environment,
    pub bind_addr: String,
    pub database_url: String,
    /// Owner connection used only to run migrations (never for requests).
    pub migrate_database_url: Option<String>,
    pub db_max_connections: u32,
    pub run_migrations: bool,
    pub auth: AuthSettings,
    pub storage: StorageSettings,
    pub scanner: ScannerSettings,
    /// Iceberg lake (US-6.2, TD-019). `RDL_LAKE__CATALOG=rest|memory|disabled`.
    pub lake: rdl_lake::LakeSettings,
    /// Read-only SQL limits (US-6.3, TD-020).
    pub query: QuerySettings,
    /// AI copilot model provider (M4). `RDL_AI__PROVIDER=disabled|anthropic|openai_compatible|bedrock|azure_openai|vertex`.
    pub ai: rdl_ai::AiSettings,
    /// Other named providers a tenant may choose instead of `ai` (US-10.6),
    /// e.g. `RDL_AI_PROVIDERS__INHOUSE__PROVIDER=openai_compatible`.
    pub ai_providers: std::collections::BTreeMap<String, rdl_ai::AiSettings>,
    /// Request rate limit per caller (KI-033); `RDL_RATE_LIMIT__REQUESTS_PER_MINUTE=0` turns it off.
    pub rate_limit: crate::ratelimit::RateLimitSettings,
    /// Statistics engine (M5, TD-028). `RDL_STATS__ENABLED`, `RDL_STATS__PYTHON`, …
    pub stats: rdl_stats::StatsSettings,
    /// Database connectors (EN-1.1, TD-051). `RDL_CONNECTORS__ENABLED`, `…__SECRET_KEY`, …
    pub connectors: ConnectorSettings,
    /// Invitation emails over SMTP (US-2.2). `RDL_EMAIL__SMTP_URL` (usually `…_FILE`), `…__FROM`, `…__PUBLIC_URL`.
    pub email: crate::email::EmailSettings,
    /// Report sharing (TD-067). `RDL_REPORTS__PUBLIC_LINKS=true` allows links that need no sign-in.
    pub reports: ReportSettings,
    /// Platform operations (AM-1, TD-072). `RDL_PLATFORM__ORG_CREATION`. The first owner is granted by `rdl-api platform-owner <email>`.
    pub platform: PlatformSettings,
    pub log_json: bool,
    /// Export traces and metrics over OTLP (endpoint from OTEL_EXPORTER_OTLP_*).
    pub otel_enabled: bool,
    pub request_timeout_secs: u64,
    pub max_body_bytes: usize,
}

/// Who may create organisations (AM-1, TD-072).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrgCreation {
    /// Any signed-in person (development and single-institution deployments).
    Open,
    /// Platform operators only, through `/v1/platform/tenants`.
    Closed,
}

/// Platform operations (AM-1, TD-072).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PlatformSettings {
    /// Unset: `closed` in staging and production, `open` otherwise.
    pub org_creation: Option<OrgCreation>,
}

impl PlatformSettings {
    pub fn creation(&self, env: Environment) -> OrgCreation {
        self.org_creation.unwrap_or(match env {
            Environment::Staging | Environment::Production => OrgCreation::Closed,
            _ => OrgCreation::Open,
        })
    }
}

/// Report sharing (TD-067).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReportSettings {
    /// Allow "anyone with the link" shares of final reports (no sign-in). Off by
    /// default; organisation-wide shares are always available.
    pub public_links: bool,
}

/// Database connectors (EN-1.1, EN-1.5, TD-051).
#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct ConnectorSettings {
    pub enabled: bool,
    /// 32 random bytes, base64 (`RDL_CONNECTORS__SECRET_KEY`, usually `…_FILE`).
    /// Encrypts stored connection passwords; changing it makes them unreadable.
    pub secret_key: Option<String>,
    /// Allowed host patterns, comma-separated (`db.example.org,*.uni.example`); empty = any host.
    pub allowed_hosts: String,
    /// Private networks that may be reached, comma-separated CIDRs (on-premises).
    pub allowed_networks: String,
    /// Allow `tls = disable` (dev/test only).
    pub allow_plaintext: bool,
    pub max_rows: u64,
    pub max_mb: u64,
    /// Per statement on the source database.
    pub timeout_secs: u64,
}

impl Default for ConnectorSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            secret_key: None,
            allowed_hosts: String::new(),
            allowed_networks: String::new(),
            allow_plaintext: false,
            max_rows: 50_000_000,
            max_mb: 2048,
            timeout_secs: 3600,
        }
    }
}

impl std::fmt::Debug for ConnectorSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectorSettings")
            .field("enabled", &self.enabled)
            .field("secret_key", &self.secret_key.as_ref().map(|_| "***"))
            .field("allowed_hosts", &self.allowed_hosts)
            .field("allowed_networks", &self.allowed_networks)
            .field("allow_plaintext", &self.allow_plaintext)
            .field("max_rows", &self.max_rows)
            .field("max_mb", &self.max_mb)
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

impl ConnectorSettings {
    fn list(s: &str) -> Vec<String> {
        s.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect()
    }

    /// Everything the API and the worker need, or why the settings are wrong.
    pub fn import_settings(&self) -> anyhow::Result<rdl_ingest::connectors::job::ImportSettings> {
        let key = self.secret_key.as_deref().ok_or_else(|| {
            anyhow::anyhow!("connectors.secret_key is required when connectors are enabled")
        })?;
        if rdl_ai::kms::is_wrapped(key) {
            // Unwrapped by `resolve_wrapped_keys` at start-up; here only its form is checked.
            rdl_ai::kms::parse(key).map_err(|e| anyhow::anyhow!("connectors.secret_key: {e}"))?;
            anyhow::bail!(
                "connectors.secret_key is still wrapped: call resolve_wrapped_keys first"
            );
        }
        let keys = rdl_db::SecretBox::from_base64(key).map_err(|e| anyhow::anyhow!(e))?;
        let allowed_networks = Self::list(&self.allowed_networks)
            .iter()
            .map(|n| rdl_ingest::connectors::safety::Network::parse(n))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow::anyhow!("connectors.allowed_networks: {e}"))?;
        if self.max_rows == 0 || self.max_mb == 0 || self.timeout_secs == 0 {
            anyhow::bail!("connectors.max_rows, max_mb and timeout_secs must be positive");
        }
        Ok(rdl_ingest::connectors::job::ImportSettings {
            keys,
            policy: rdl_ingest::connectors::safety::Policy {
                allowed_hosts: Self::list(&self.allowed_hosts),
                allowed_networks,
                allow_plaintext: self.allow_plaintext,
            },
            limits: rdl_ingest::connectors::Limits {
                max_rows: self.max_rows,
                max_bytes: self.max_mb * 1024 * 1024,
                timeout: std::time::Duration::from_secs(self.timeout_secs),
            },
            catalogs: Some(std::sync::Arc::new(rdl_lake::external::IcebergRest)),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct QuerySettings {
    pub max_memory_mb: u64,
    pub timeout_secs: u64,
    pub max_rows: usize,
    pub max_concurrent_per_tenant: u32,
    /// Background runs (worker): larger limits, result stored as Parquet.
    pub job_max_memory_mb: u64,
    pub job_timeout_secs: u64,
    pub job_max_rows: usize,
}

impl Default for QuerySettings {
    fn default() -> Self {
        Self {
            max_memory_mb: 256,
            timeout_secs: 20,
            max_rows: 10_000,
            max_concurrent_per_tenant: 4,
            job_max_memory_mb: 1024,
            job_timeout_secs: 900,
            job_max_rows: 1_000_000,
        }
    }
}

impl QuerySettings {
    pub fn limits(&self) -> rdl_lake::query::QueryLimits {
        rdl_lake::query::QueryLimits {
            max_memory_bytes: (self.max_memory_mb as usize) << 20,
            timeout: std::time::Duration::from_secs(self.timeout_secs),
            max_rows: self.max_rows,
        }
    }

    pub fn job_limits(&self) -> rdl_lake::query::QueryLimits {
        rdl_lake::query::QueryLimits {
            max_memory_bytes: (self.job_max_memory_mb as usize) << 20,
            timeout: std::time::Duration::from_secs(self.job_timeout_secs),
            max_rows: self.job_max_rows,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Shared-secret HS256 tokens from `dev-token`. Refused outside dev/test.
    DevHs256,
    /// Tokens from an OIDC provider, verified against its JWKS (ID-004).
    Oidc,
}

#[derive(Clone, Deserialize)]
pub struct AuthSettings {
    pub mode: AuthMode,
    pub issuer: String,
    pub audience: String,
    #[serde(default)]
    pub hs256_secret: Option<String>,
    /// Explicit JWKS URL; when absent it is discovered from
    /// `{issuer}/.well-known/openid-configuration`.
    #[serde(default)]
    pub jwks_url: Option<String>,
    /// Accepted asymmetric algorithms for OIDC tokens.
    pub algorithms: Vec<String>,
    /// Reject tokens whose `amr` claim does not include "mfa".
    pub require_mfa: bool,
    /// Sensitive actions (SSO, SCIM tokens, ownership, organisation deletion) need a sign-in
    /// no older than this many seconds (`auth_time` claim). 0 turns the check off.
    pub step_up_max_age_secs: u64,
    pub leeway_secs: u64,
    /// How long fetched keys are considered fresh.
    pub jwks_ttl_secs: u64,
    /// Minimum gap between JWKS fetches triggered by unknown key ids.
    pub jwks_min_refresh_secs: u64,
}

impl std::fmt::Debug for AuthSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthSettings")
            .field("mode", &self.mode)
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field(
                "hs256_secret",
                &self.hs256_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("jwks_url", &self.jwks_url)
            .field("algorithms", &self.algorithms)
            .field("require_mfa", &self.require_mfa)
            .finish()
    }
}

#[derive(Deserialize)]
struct Raw {
    env: Environment,
    bind_addr: String,
    database_url: String,
    #[serde(default)]
    migrate_database_url: Option<String>,
    db_max_connections: u32,
    run_migrations: bool,
    auth: AuthSettings,
    storage: StorageSettings,
    scanner: ScannerSettings,
    lake: rdl_lake::LakeSettings,
    query: QuerySettings,
    ai: rdl_ai::AiSettings,
    #[serde(default)]
    ai_providers: std::collections::BTreeMap<String, rdl_ai::AiSettings>,
    #[serde(default)]
    rate_limit: crate::ratelimit::RateLimitSettings,
    #[serde(default)]
    stats: rdl_stats::StatsSettings,
    #[serde(default)]
    connectors: ConnectorSettings,
    #[serde(default)]
    email: crate::email::EmailSettings,
    #[serde(default)]
    reports: ReportSettings,
    #[serde(default)]
    platform: PlatformSettings,
    log_json: bool,
    otel_enabled: bool,
    request_timeout_secs: u64,
    max_body_bytes: usize,
}

/// US-1.5: secrets from files. For every `RDL_<KEY>_FILE=<path>` the file's
/// contents (one trailing newline removed) become `RDL_<KEY>`, taking
/// precedence over a plain `RDL_<KEY>`. This is how mounted Kubernetes
/// secrets, Docker secrets and Vault Agent files are consumed, so secret
/// values never need to appear in the process environment or manifests.
pub fn file_secrets(
    vars: impl IntoIterator<Item = (String, String)>,
) -> anyhow::Result<std::collections::HashMap<String, String>> {
    let mut out = std::collections::HashMap::new();
    for (k, path) in vars {
        let Some(key) = k
            .strip_suffix("_FILE")
            .filter(|key| key.starts_with("RDL_") && key.len() > 4)
        else {
            continue;
        };
        let v = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("{k}: cannot read {path}: {e}"))?;
        let v = v.strip_suffix('\n').unwrap_or(&v);
        let v = v.strip_suffix('\r').unwrap_or(v);
        out.insert(key.to_string(), v.to_string());
    }
    Ok(out)
}

impl Settings {
    pub fn load() -> anyhow::Result<Self> {
        Self::load_from(std::env::vars())
    }

    /// Load from the given variables instead of the process environment.
    pub fn load_from(vars: impl IntoIterator<Item = (String, String)>) -> anyhow::Result<Self> {
        let vars: std::collections::HashMap<String, String> = vars
            .into_iter()
            .filter(|(k, _)| k.starts_with("RDL_"))
            .collect();
        let from_files = file_secrets(vars.clone())?;
        let c = config::Config::builder()
            .set_default("env", "dev")?
            .set_default("bind_addr", "0.0.0.0:8080")?
            .set_default("db_max_connections", 10)?
            .set_default("run_migrations", false)?
            .set_default("log_json", false)?
            .set_default("otel_enabled", false)?
            .set_default("request_timeout_secs", 30)?
            .set_default("max_body_bytes", 1_048_576)?
            .set_default("auth.mode", "dev_hs256")?
            .set_default("auth.issuer", "rdl-dev")?
            .set_default("auth.audience", "rdl-api")?
            .set_default("auth.algorithms", vec!["RS256", "ES256"])?
            .set_default("auth.require_mfa", false)?
            .set_default("auth.step_up_max_age_secs", 0)?
            .set_default("auth.leeway_secs", 30)?
            .set_default("auth.jwks_ttl_secs", 600)?
            .set_default("auth.jwks_min_refresh_secs", 30)?
            .set_default("storage.backend", "local")?
            .set_default("storage.local_path", "./data/objects")?
            .set_default("storage.max_upload_bytes", 2_147_483_648_u64)?
            .set_default("scanner.mode", "disabled")?
            .set_default("scanner.timeout_secs", 300)?
            .set_default("lake.catalog", "disabled")?
            .set_default("ai.provider", "disabled")?
            .set_default("query.max_memory_mb", 256)?
            .set_default("query.timeout_secs", 20)?
            .set_default("query.max_rows", 10_000)?
            .set_default("query.max_concurrent_per_tenant", 4)?
            .set_default("query.job_max_memory_mb", 1024)?
            .set_default("query.job_timeout_secs", 900)?
            .set_default("query.job_max_rows", 1_000_000)?
            .add_source(config::File::with_name("config/api").required(false))
            .add_source(
                config::Environment::with_prefix("RDL")
                    .prefix_separator("_")
                    .separator("__")
                    .list_separator(",")
                    .with_list_parse_key("auth.algorithms")
                    .try_parsing(true)
                    .source(Some(vars.into_iter().collect())),
            )
            .add_source(
                config::Environment::with_prefix("RDL")
                    .prefix_separator("_")
                    .separator("__")
                    .list_separator(",")
                    .with_list_parse_key("auth.algorithms")
                    .try_parsing(true)
                    .source(Some(from_files.into_iter().collect())),
            )
            .build()?;
        let r: Raw = c.try_deserialize()?;
        let s = Settings {
            env: r.env,
            bind_addr: r.bind_addr,
            database_url: r.database_url,
            migrate_database_url: r.migrate_database_url,
            db_max_connections: r.db_max_connections,
            run_migrations: r.run_migrations,
            auth: r.auth,
            storage: r.storage,
            scanner: r.scanner,
            lake: r.lake,
            query: r.query,
            ai: r.ai,
            ai_providers: r.ai_providers,
            rate_limit: r.rate_limit,
            stats: r.stats,
            connectors: r.connectors,
            email: r.email,
            reports: r.reports,
            platform: r.platform,
            log_json: r.log_json,
            otel_enabled: r.otel_enabled,
            request_timeout_secs: r.request_timeout_secs,
            max_body_bytes: r.max_body_bytes,
        };
        s.validate()?;
        Ok(s)
    }

    /// EN-3.5: unwrap keys given as `kms:…` references with the cloud key
    /// service, once, before the API or worker starts. Plain keys are left as they are.
    pub async fn resolve_wrapped_keys(&mut self) -> anyhow::Result<()> {
        if let Some(k) = self.connectors.secret_key.clone()
            && rdl_ai::kms::is_wrapped(&k)
        {
            use base64::Engine as _;
            let raw = rdl_ai::kms::unwrap(&k)
                .await
                .map_err(|e| anyhow::anyhow!("connectors.secret_key: {e}"))?;
            self.connectors.secret_key =
                Some(base64::engine::general_purpose::STANDARD.encode(raw));
            tracing::info!("connector key unwrapped with the cloud key service");
        }
        Ok(())
    }

    /// Fail closed on unsafe combinations.
    pub fn validate(&self) -> anyhow::Result<()> {
        self.email.validate(self.env)?;
        if self.connectors.enabled {
            match self.connectors.secret_key.as_deref() {
                // A wrapped key is checked for form here and unwrapped at start-up (EN-3.5).
                Some(k) if rdl_ai::kms::is_wrapped(k) => {
                    rdl_ai::kms::parse(k)
                        .map_err(|e| anyhow::anyhow!("connectors.secret_key: {e}"))?;
                }
                _ => {
                    self.connectors.import_settings()?;
                }
            }
        }
        let q = &self.query;
        if q.timeout_secs == 0 || q.timeout_secs >= self.request_timeout_secs {
            anyhow::bail!("query.timeout_secs must be between 1 and request_timeout_secs - 1");
        }
        if q.max_rows == 0
            || q.max_rows > 100_000
            || q.max_memory_mb == 0
            || q.max_concurrent_per_tenant == 0
            || q.job_max_rows == 0
            || q.job_max_rows > 50_000_000
            || q.job_max_memory_mb == 0
            || q.job_timeout_secs == 0
        {
            anyhow::bail!("query limits must be positive (max_rows <= 100000)");
        }
        let a = &self.auth;
        match a.mode {
            AuthMode::DevHs256 => {
                if !matches!(self.env, Environment::Dev | Environment::Test) {
                    anyhow::bail!(
                        "auth.mode=dev_hs256 is only allowed when RDL_ENV is dev or test"
                    );
                }
                if a.hs256_secret.as_deref().map_or(0, str::len) < 32 {
                    anyhow::bail!("RDL_AUTH__HS256_SECRET must be at least 32 bytes");
                }
            }
            AuthMode::Oidc => {
                if a.algorithms.is_empty() {
                    anyhow::bail!("auth.algorithms must not be empty");
                }
                for alg in &a.algorithms {
                    if !matches!(
                        alg.as_str(),
                        "RS256"
                            | "RS384"
                            | "RS512"
                            | "PS256"
                            | "PS384"
                            | "PS512"
                            | "ES256"
                            | "ES384"
                    ) {
                        anyhow::bail!(
                            "auth.algorithms: {alg} is not an accepted asymmetric algorithm"
                        );
                    }
                }
                let prod = matches!(self.env, Environment::Staging | Environment::Production);
                let urls = std::iter::once(a.issuer.as_str()).chain(a.jwks_url.as_deref());
                for u in urls {
                    if prod && !u.starts_with("https://") {
                        anyhow::bail!(
                            "{u}: OIDC issuer and JWKS URLs must use https outside dev/test"
                        );
                    }
                }
                if a.hs256_secret.is_some() && prod {
                    anyhow::bail!("RDL_AUTH__HS256_SECRET must not be set outside dev/test");
                }
            }
        }
        for (name, p) in &self.ai_providers {
            if !rdl_ai::valid_provider_name(name) {
                anyhow::bail!(
                    "ai_providers.{name}: names are lowercase letters, digits and dashes"
                );
            }
            if p.label().is_none() {
                anyhow::bail!(
                    "ai_providers.{name}: a named provider cannot be disabled; remove it instead"
                );
            }
        }
        if matches!(self.env, Environment::Staging | Environment::Production) {
            if matches!(
                self.storage.backend,
                StorageBackend::Memory | StorageBackend::Local
            ) {
                anyhow::bail!("storage.backend must be s3, azure or gcs outside dev/test");
            }
            if self.storage.s3_allow_http {
                anyhow::bail!("storage.s3_allow_http is not allowed outside dev/test");
            }
            if !self.lake.is_production_grade() {
                anyhow::bail!(
                    "lake.catalog must be rest outside dev/test (TD-019: Lakekeeper with vended credentials)"
                );
            }
            if self.stats.enabled && self.stats.sandbox == rdl_stats::SandboxMode::Off {
                anyhow::bail!(
                    "stats.sandbox must not be off outside dev/test (KI-027: the engine runs confined by Landlock)"
                );
            }
            if self.connectors.allow_plaintext {
                anyhow::bail!(
                    "connectors.allow_plaintext is not allowed outside dev/test (TD-051)"
                );
            }
            if self.scanner.mode != ScannerMode::Clamd {
                anyhow::bail!(
                    "scanner.mode must be clamd outside dev/test (KI-016: uploads must be malware-scanned)"
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Settings {
        Settings {
            env: Environment::Dev,
            bind_addr: String::new(),
            database_url: String::new(),
            migrate_database_url: None,
            db_max_connections: 1,
            run_migrations: false,
            auth: AuthSettings {
                mode: AuthMode::DevHs256,
                issuer: "rdl-dev".into(),
                audience: "rdl-api".into(),
                hs256_secret: Some("s".repeat(32)),
                jwks_url: None,
                algorithms: vec!["RS256".into()],
                require_mfa: false,
                step_up_max_age_secs: 0,
                leeway_secs: 30,
                jwks_ttl_secs: 600,
                jwks_min_refresh_secs: 30,
            },
            storage: StorageSettings::memory(),
            scanner: ScannerSettings {
                mode: ScannerMode::Disabled,
                clamd_addr: None,
                timeout_secs: 5,
            },
            lake: Default::default(),
            ai: Default::default(),
            ai_providers: Default::default(),
            rate_limit: Default::default(),
            stats: Default::default(),
            connectors: Default::default(),
            email: Default::default(),
            reports: Default::default(),
            platform: Default::default(),
            query: Default::default(),
            log_json: false,
            otel_enabled: false,
            request_timeout_secs: 30,
            max_body_bytes: 1,
        }
    }

    /// The Kubernetes base ConfigMap (deploy/k8s) is a valid production
    /// configuration once its secret files exist: catches misspelled values
    /// and settings the production checks would refuse.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn kubernetes_base_config_is_a_valid_production_config() {
        let yaml = include_str!("../../../deploy/k8s/base/configmap.yaml");
        let dir = tempfile::tempdir().unwrap();
        let mut vars: Vec<(String, String)> = Vec::new();
        let mut in_data = false;
        for line in yaml.lines() {
            if line.starts_with("data:") {
                in_data = true;
                continue;
            }
            if !in_data || !line.starts_with("  ") || line.trim_start().starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.trim().split_once(": ") else {
                continue;
            };
            let v = if k.ends_with("_FILE") {
                let f = dir.path().join(k);
                std::fs::write(&f, "secret-from-file\n").unwrap();
                f.to_string_lossy().into_owned()
            } else {
                v.trim().trim_matches('"').to_string()
            };
            vars.push((k.to_string(), v));
        }
        assert!(vars.len() > 15, "parsed {} keys", vars.len());
        let db = dir.path().join("db");
        std::fs::write(&db, "postgres://rdl_api@db/rdl").unwrap();
        vars.push((
            "RDL_DATABASE_URL_FILE".into(),
            db.to_string_lossy().into_owned(),
        ));
        let s = Settings::load_from(vars.clone()).unwrap();
        assert_eq!(s.env, Environment::Production);
        assert_eq!(s.database_url, "postgres://rdl_api@db/rdl");
        assert_eq!(s.auth.mode, AuthMode::Oidc);
        assert!(s.stats.enabled);
        let mut bad = vars;
        bad.retain(|(k, _)| k != "RDL_SCANNER__MODE");
        let err = Settings::load_from(bad).unwrap_err().to_string();
        assert!(err.contains("scanner"), "{err}");
    }

    /// US-10.6: named providers load from `RDL_AI_PROVIDERS__<NAME>__…`,
    /// their keys can come from files, and bad names are refused.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn named_ai_providers_load_from_env() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("k");
        std::fs::write(&key, "in-house-key\n").unwrap();
        let base: Vec<(String, String)> = vec![
            ("RDL_DATABASE_URL".into(), "postgres://x@db/rdl".into()),
            ("RDL_AUTH__HS256_SECRET".into(), "s".repeat(32)),
            ("RDL_AI__PROVIDER".into(), "anthropic".into()),
            ("RDL_AI__API_KEY".into(), "default-key".into()),
            ("RDL_AI__MODEL".into(), "claude-sonnet-5-5".into()),
            (
                "RDL_AI_PROVIDERS__INHOUSE__PROVIDER".into(),
                "openai_compatible".into(),
            ),
            (
                "RDL_AI_PROVIDERS__INHOUSE__BASE_URL".into(),
                "http://llm.internal:8000/v1".into(),
            ),
            (
                "RDL_AI_PROVIDERS__INHOUSE__MODEL".into(),
                "llama-4-70b".into(),
            ),
            (
                "RDL_AI_PROVIDERS__INHOUSE__API_KEY_FILE".into(),
                key.to_string_lossy().into_owned(),
            ),
        ];
        let s = Settings::load_from(base.clone()).unwrap();
        assert_eq!(s.ai.label().as_deref(), Some("anthropic:claude-sonnet-5-5"));
        let inhouse = &s.ai_providers["inhouse"];
        assert_eq!(
            inhouse.label().as_deref(),
            Some("openai-compatible:llama-4-70b")
        );
        assert!(
            matches!(inhouse, rdl_ai::AiSettings::OpenaiCompatible { api_key: Some(k), .. } if k == "in-house-key")
        );
        // EN-4.1 / EN-4.3 (TD-054): cloud model services as named providers.
        let mut clouds = base.clone();
        for (k, v) in [
            ("RDL_AI_PROVIDERS__AWS__PROVIDER", "bedrock"),
            ("RDL_AI_PROVIDERS__AWS__REGION", "eu-central-1"),
            (
                "RDL_AI_PROVIDERS__AWS__MODEL",
                "eu.anthropic.claude-sonnet-4-5-20250929-v1:0",
            ),
            ("RDL_AI_PROVIDERS__EU-AZURE__PROVIDER", "azure_openai"),
            (
                "RDL_AI_PROVIDERS__EU-AZURE__ENDPOINT",
                "https://uni.openai.azure.com",
            ),
            ("RDL_AI_PROVIDERS__EU-AZURE__DEPLOYMENT", "research-gpt"),
            ("RDL_AI_PROVIDERS__EU-AZURE__API_KEY", "az-key"),
            ("RDL_AI_PROVIDERS__GCP__PROVIDER", "vertex"),
            ("RDL_AI_PROVIDERS__GCP__PROJECT", "uni-research"),
            ("RDL_AI_PROVIDERS__GCP__LOCATION", "europe-west4"),
            ("RDL_AI_PROVIDERS__GCP__MODEL", "gemini-2.5-pro"),
            ("RDL_AI_PROVIDERS__GCP__TIMEOUT_SECS", "60"),
        ] {
            clouds.push((k.into(), v.into()));
        }
        let s = Settings::load_from(clouds).unwrap();
        assert!(
            matches!(&s.ai_providers["aws"], rdl_ai::AiSettings::Bedrock { region, api_key: None, .. } if region == "eu-central-1")
        );
        assert_eq!(
            s.ai_providers["aws"].label().as_deref(),
            Some("bedrock:eu.anthropic.claude-sonnet-4-5-20250929-v1:0")
        );
        assert!(
            matches!(&s.ai_providers["eu-azure"], rdl_ai::AiSettings::AzureOpenai { api_version, api_key: Some(k), .. } if api_version == "2024-10-21" && k == "az-key")
        );
        assert!(
            !format!("{:?}", s.ai_providers["eu-azure"]).contains("az-key"),
            "key redacted"
        );
        assert!(s.ai_providers["eu-azure"].build().unwrap().is_some());
        assert_eq!(
            s.ai_providers["gcp"].label().as_deref(),
            Some("vertex:gemini-2.5-pro")
        );
        assert!(
            matches!(&s.ai_providers["gcp"], rdl_ai::AiSettings::Vertex { vertex, timeout_secs: 60, .. } if vertex.project == "uni-research" && vertex.location == "europe-west4")
        );

        let mut bad = base;
        bad.push(("RDL_AI_PROVIDERS__-X__PROVIDER".into(), "disabled".into()));
        assert!(Settings::load_from(bad).is_err());
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn secrets_can_come_from_files() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("db");
        std::fs::write(&f, "postgres://secret@db/rdl\n").unwrap();
        let got = file_secrets([
            (
                "RDL_DATABASE_URL_FILE".to_string(),
                f.to_string_lossy().into_owned(),
            ),
            ("HOME_FILE".to_string(), "/nope".to_string()),
            ("RDL_FILE".to_string(), "/nope".to_string()),
        ])
        .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got["RDL_DATABASE_URL"], "postgres://secret@db/rdl");
        let err =
            file_secrets([("RDL_X_FILE".to_string(), "/does/not/exist".to_string())]).unwrap_err();
        assert!(err.to_string().contains("RDL_X_FILE"));
    }

    // Env vars are process-global, so all env-driven assertions live in one test.
    #[test]
    #[allow(unsafe_code, clippy::unwrap_used)]
    fn loads_from_rdl_env_vars_and_rejects_short_secrets() {
        // SAFETY: the only test in this binary touching these variables.
        unsafe {
            std::env::set_var("RDL_DATABASE_URL", "postgres://x@y/z");
            std::env::set_var("RDL_AUTH__HS256_SECRET", "s".repeat(32));
            std::env::set_var("RDL_AUTH__AUDIENCE", "aud-x");
            std::env::set_var("RDL_DB_MAX_CONNECTIONS", "7");
            std::env::set_var("RDL_AUTH__ALGORITHMS", "RS256,ES384");
            std::env::set_var("RDL_LAKE__CATALOG", "rest");
            std::env::set_var("RDL_LAKE__URI", "http://lakekeeper:8181/catalog");
            std::env::set_var("RDL_LAKE__WAREHOUSE", "rdl");
            std::env::set_var("RDL_LAKE__TABLE_ROOT", "s3://rdl");
        }
        let s = Settings::load().unwrap();
        assert_eq!(s.database_url, "postgres://x@y/z");
        assert_eq!(s.auth.audience, "aud-x");
        assert_eq!(s.auth.issuer, "rdl-dev");
        assert_eq!(s.auth.mode, AuthMode::DevHs256);
        assert_eq!(s.env, Environment::Dev);
        assert_eq!(s.db_max_connections, 7);
        assert_eq!(s.auth.algorithms, vec!["RS256", "ES384"]);
        assert_eq!(
            s.lake,
            rdl_lake::LakeSettings::Rest {
                uri: "http://lakekeeper:8181/catalog".into(),
                warehouse: "rdl".into(),
                table_root: Some("s3://rdl".into()),
                token: None,
                credential: None,
                oauth2_server_uri: None,
            }
        );
        assert!(
            !format!("{:?}", s.auth).contains("sssss"),
            "secret must be redacted"
        );

        unsafe { std::env::set_var("RDL_AUTH__HS256_SECRET", "short") };
        assert!(Settings::load().is_err());
    }

    #[test]
    fn query_limits_must_fit_the_request_timeout() {
        let mut s = base();
        s.validate().expect("defaults are valid");
        s.query.timeout_secs = s.request_timeout_secs;
        assert!(
            s.validate().is_err(),
            "query deadline must be shorter than the request timeout"
        );
        s.query.timeout_secs = 5;
        s.query.max_rows = 0;
        assert!(s.validate().is_err());
        s.query.max_rows = 1_000_000;
        assert!(s.validate().is_err());
    }

    #[test]
    fn dev_tokens_are_refused_outside_dev_and_test() {
        let mut s = base();
        s.validate().expect("dev ok");
        for env in [Environment::Staging, Environment::Production] {
            s.env = env;
            assert!(s.validate().is_err(), "{env:?}");
        }
    }

    #[test]
    fn cloud_storage_backends_build_from_settings() {
        // EN-3.1 / EN-3.2 / EN-3.3 (TD-053): no network is used to build a store.
        let mut st = StorageSettings::memory();
        st.backend = StorageBackend::S3;
        st.s3_endpoint = Some("https://s3.eu-west-1.amazonaws.com".into());
        st.s3_bucket = Some("rdl".into());
        st.build().expect("no keys: platform identity (IRSA)");
        st.s3_access_key = Some("AKIA".into());
        assert!(st.build().is_err(), "an access key without its secret");
        st.s3_secret_key = Some("secret".into());
        st.build().expect("static keys");

        let mut az = StorageSettings::memory();
        az.backend = StorageBackend::Azure;
        az.azure_account = Some("rdlstore".into());
        assert!(az.build().is_err(), "container required");
        az.azure_container = Some("rdl".into());
        az.build().expect("workload identity");
        az.azure_access_key = Some("a2V5".into());
        az.build().expect("account key");
        assert!(!format!("{az:?}").contains("a2V5"), "key redacted");

        let mut gcs = StorageSettings::memory();
        gcs.backend = StorageBackend::Gcs;
        assert!(gcs.build().is_err(), "bucket required");
        gcs.gcs_bucket = Some("rdl".into());
        gcs.gcs_service_account_key = Some("not json".into());
        assert!(
            gcs.build().is_err(),
            "a malformed key is refused at start-up"
        );
        assert!(!format!("{gcs:?}").contains("not json"), "key redacted");
    }

    #[tokio::test]
    async fn wrapped_connector_keys_are_checked_then_unwrapped_at_start() {
        // EN-3.5: a kms: reference passes validation by its form alone.
        let mut s = base();
        s.connectors.enabled = true;
        s.connectors.secret_key =
            Some("kms:aws:arn:aws:kms:eu-central-1:111122223333:key/k:d3JhcHBlZA==".into());
        s.validate().expect("a well-formed reference is valid");
        assert!(
            s.connectors
                .import_settings()
                .err()
                .unwrap()
                .to_string()
                .contains("still wrapped")
        );
        s.connectors.secret_key = Some("kms:aws:key/k:d3JhcHBlZA==".into());
        assert!(s.validate().is_err(), "an AWS key must be an ARN");
        // A plain key needs no unwrapping.
        use base64::Engine as _;
        let plain = base64::engine::general_purpose::STANDARD.encode([9u8; 32]);
        s.connectors.secret_key = Some(plain.clone());
        s.resolve_wrapped_keys().await.unwrap();
        assert_eq!(s.connectors.secret_key.as_deref(), Some(plain.as_str()));
        s.connectors.import_settings().expect("plain key");
    }

    #[test]
    fn production_accepts_each_cloud_backend() {
        let prod = |backend| {
            let mut s = base();
            s.env = Environment::Production;
            s.auth.mode = AuthMode::Oidc;
            s.auth.hs256_secret = None;
            s.auth.issuer = "https://idp.example.org/realms/rdl".into();
            s.scanner.mode = ScannerMode::Clamd;
            s.lake = rdl_lake::LakeSettings::Rest {
                uri: "https://lakekeeper/catalog".into(),
                warehouse: "rdl".into(),
                table_root: None,
                token: None,
                credential: Some("client:secret".into()),
                oauth2_server_uri: None,
            };
            s.storage.backend = backend;
            s.validate()
        };
        for backend in [
            StorageBackend::S3,
            StorageBackend::Azure,
            StorageBackend::Gcs,
        ] {
            prod(backend).unwrap_or_else(|e| panic!("{backend:?}: {e}"));
        }
        for backend in [StorageBackend::Local, StorageBackend::Memory] {
            assert!(
                prod(backend)
                    .unwrap_err()
                    .to_string()
                    .contains("s3, azure or gcs"),
                "{backend:?}"
            );
        }
    }

    #[test]
    fn production_oidc_requires_https_and_asymmetric_algorithms() {
        let mut s = base();
        s.env = Environment::Production;
        s.auth.mode = AuthMode::Oidc;
        s.auth.hs256_secret = None;
        s.auth.issuer = "https://idp.example.org/realms/rdl".into();
        assert!(s.validate().is_err(), "memory storage in production");
        s.storage.backend = StorageBackend::S3;
        assert!(s.validate().is_err(), "unscanned uploads in production");
        s.scanner.mode = ScannerMode::Clamd;
        assert!(s.validate().is_err(), "no lake catalog in production");
        s.lake = rdl_lake::LakeSettings::Memory {
            root: "/tmp/x".into(),
        };
        assert!(
            s.validate().is_err(),
            "in-memory lake catalog in production"
        );
        s.lake = rdl_lake::LakeSettings::Rest {
            uri: "https://lakekeeper/catalog".into(),
            warehouse: "rdl".into(),
            table_root: None,
            token: None,
            credential: Some("client:secret-value".into()),
            oauth2_server_uri: None,
        };
        s.validate().expect("valid production config");
        assert!(
            !format!("{:?}", s.lake).contains("secret-value"),
            "catalog credential redacted"
        );
        s.storage.s3_allow_http = true;
        assert!(s.validate().is_err(), "plain-http S3 in production");
        s.storage.s3_allow_http = false;
        s.auth.jwks_url = Some("http://idp.example.org/jwks".into());
        assert!(s.validate().is_err(), "http JWKS in production");
        s.auth.jwks_url = None;
        s.auth.algorithms = vec!["HS256".into()];
        assert!(s.validate().is_err(), "symmetric alg in OIDC mode");
        s.auth.algorithms = vec!["RS256".into()];
        s.auth.hs256_secret = Some("x".repeat(40));
        assert!(s.validate().is_err(), "dev secret present in production");
    }
}
