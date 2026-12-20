//! TXT lookups for domain verification (AM-2.5). The default asks a DNS-over-HTTPS
//! JSON endpoint; tests swap in a fixed answer.

use std::future::Future;
use std::pin::Pin;

pub type TxtFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<String>, String>> + Send + 'a>>;

pub trait TxtResolver: Send + Sync {
    /// The TXT records at `name`, without surrounding quotes.
    fn txt<'a>(&'a self, name: &'a str) -> TxtFuture<'a>;
}

pub struct DohResolver {
    pub url: String,
    pub client: reqwest::Client,
}

impl Default for DohResolver {
    fn default() -> Self {
        Self {
            url: "https://dns.google/resolve".into(),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap_or_default(),
        }
    }
}

impl TxtResolver for DohResolver {
    fn txt<'a>(&'a self, name: &'a str) -> TxtFuture<'a> {
        Box::pin(self.lookup(name))
    }
}

impl DohResolver {
    async fn lookup(&self, name: &str) -> Result<Vec<String>, String> {
        // Names here are `_rdl-verify.` plus a validated domain: letters, digits, dot, dash.
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err("invalid name".into());
        }
        let v: serde_json::Value = self
            .client
            .get(format!("{}?name={name}&type=TXT", self.url))
            .header("accept", "application/dns-json")
            .send()
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(v["Answer"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["type"] == 16)
            .filter_map(|a| a["data"].as_str())
            .map(|d| d.trim_matches('"').to_string())
            .collect())
    }
}
