//! Layered configuration: defaults < config/*.toml < RDL_* environment variables.
//! Secrets come from the environment (or the deployment's secret mechanism),
//! never from committed files.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Settings {
    pub bind_addr: String,
    pub database_url: String,
    /// Owner connection used only to run migrations (never for requests).
    #[serde(default)]
    pub migrate_database_url: Option<String>,
    pub db_max_connections: u32,
    pub run_migrations: bool,
    pub auth: AuthSettings,
    pub log_json: bool,
    pub request_timeout_secs: u64,
    pub max_body_bytes: usize,
}

#[derive(Clone, Deserialize)]
pub struct AuthSettings {
    pub issuer: String,
    pub audience: String,
    /// HS256 shared secret — development and tests only. Production uses the
    /// identity provider's JWKS (backlog ID-004).
    pub hs256_secret: String,
}

impl std::fmt::Debug for AuthSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthSettings")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("hs256_secret", &"<redacted>")
            .finish()
    }
}

impl Settings {
    pub fn load() -> anyhow::Result<Self> {
        let s = config::Config::builder()
            .set_default("bind_addr", "0.0.0.0:8080")?
            .set_default("db_max_connections", 10)?
            .set_default("run_migrations", false)?
            .set_default("log_json", false)?
            .set_default("request_timeout_secs", 30)?
            .set_default("max_body_bytes", 1_048_576)?
            .set_default("auth.issuer", "rdl-dev")?
            .set_default("auth.audience", "rdl-api")?
            .add_source(config::File::with_name("config/api").required(false))
            .add_source(
                config::Environment::with_prefix("RDL")
                    .prefix_separator("_")
                    .separator("__"),
            )
            .build()?;
        let settings: Settings = s.try_deserialize()?;
        if settings.auth.hs256_secret.len() < 32 {
            anyhow::bail!("RDL_AUTH__HS256_SECRET must be at least 32 bytes");
        }
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Env vars are process-global, so all env-driven assertions live in one test.
    #[test]
    #[allow(unsafe_code, clippy::unwrap_used)]
    fn loads_from_rdl_env_vars_and_rejects_short_secrets() {
        // SAFETY: single test touching these variables; no concurrent readers.
        unsafe {
            std::env::set_var("RDL_DATABASE_URL", "postgres://x@y/z");
            std::env::set_var("RDL_AUTH__HS256_SECRET", "s".repeat(32));
            std::env::set_var("RDL_AUTH__AUDIENCE", "aud-x");
            std::env::set_var("RDL_DB_MAX_CONNECTIONS", "7");
        }
        let s = Settings::load().unwrap();
        assert_eq!(s.database_url, "postgres://x@y/z");
        assert_eq!(s.auth.audience, "aud-x");
        assert_eq!(s.auth.issuer, "rdl-dev");
        assert_eq!(s.db_max_connections, 7);
        assert!(
            !format!("{:?}", s.auth).contains("sssss"),
            "secret must be redacted in Debug"
        );

        unsafe { std::env::set_var("RDL_AUTH__HS256_SECRET", "short") };
        assert!(Settings::load().is_err());
    }
}
