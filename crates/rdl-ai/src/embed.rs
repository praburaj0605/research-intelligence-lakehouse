//! Search by meaning (US-5.6, TD-068): text embeddings from the configured
//! AI provider. A table is described by its metadata only (title, SQL name,
//! description, tags, column names and column meanings), never by its
//! values; restricted tables and sensitive columns are left out, as for the
//! copilot (TD-031).

use crate::provider::{ChatAuth, LlmError, http_error};
use rdl_db::DatasetTable;
use sha2::{Digest, Sha256};
use std::future::Future;
use std::pin::Pin;

/// Most texts sent in one request.
pub const BATCH: usize = 64;
/// At most this many characters of a description are embedded.
const MAX_CHARS: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedKind {
    /// A table's description, stored.
    Document,
    /// A search, embedded once and thrown away.
    Query,
}

pub type EmbedFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Vec<Vec<f32>>, LlmError>> + Send + 'a>>;

pub trait Embedder: Send + Sync {
    /// One vector per text, in order, scaled to unit length.
    fn embed(&self, texts: Vec<String>, kind: EmbedKind) -> EmbedFuture<'_>;
    /// `provider:model`, stored with each vector: vectors of different models are never compared.
    fn name(&self) -> String;
}

/// `[[f32]]` from a JSON array of `n` number arrays, each scaled to unit length.
pub(crate) fn vectors(v: &serde_json::Value, n: usize) -> Result<Vec<Vec<f32>>, LlmError> {
    let bad = || LlmError::Provider("the embedding response has an unexpected shape".into());
    let rows = v.as_array().ok_or_else(bad)?;
    if rows.len() != n {
        return Err(bad());
    }
    rows.iter()
        .map(|r| {
            let mut x: Vec<f32> = r
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|f| f.as_f64().map(|f| f as f32).ok_or_else(bad))
                .collect::<Result<_, _>>()?;
            if x.is_empty() || x.len() > 8192 {
                return Err(bad());
            }
            let norm = x.iter().map(|f| f * f).sum::<f32>().sqrt();
            if !norm.is_finite() || norm == 0.0 {
                return Err(bad());
            }
            x.iter_mut().for_each(|f| *f /= norm);
            Ok(x)
        })
        .collect()
}

/// Cosine similarity of two unit vectors; 0 when their lengths differ.
pub fn similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// What is embedded for a table, or None when a model may not see it.
pub fn describe(t: &DatasetTable, meaning_terms: &str) -> Option<String> {
    if !crate::policy::ai_visible(t) {
        return None;
    }
    let columns: Vec<&str> = t
        .column_names
        .split(' ')
        .filter(|c| !c.is_empty() && !t.sensitive_columns.iter().any(|s| s == c))
        .collect();
    let mut text = format!(
        "{}\nSQL name: {}\n{}\nTags: {}\nColumns: {}",
        t.title,
        t.alias,
        t.description,
        t.tags.join(", "),
        columns.join(", ").replace('_', " "),
    );
    if !meaning_terms.is_empty() {
        text.push_str("\nColumn meanings: ");
        text.push_str(meaning_terms);
    }
    Some(text.chars().take(MAX_CHARS).collect())
}

/// Identifies the text a vector was made from, so a changed table is embedded again.
pub fn text_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// OpenAI's `/v1/embeddings` shape: OpenAI, vLLM, Ollama, LiteLLM, Azure OpenAI.
pub(crate) struct OpenAiEmbeddings {
    pub(crate) http: reqwest::Client,
    pub(crate) auth: ChatAuth,
    pub(crate) url: String,
    /// Sent as `model` (not for Azure, where the deployment is in the URL).
    pub(crate) model: Option<String>,
    pub(crate) label: String,
}

impl Embedder for OpenAiEmbeddings {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn embed(&self, texts: Vec<String>, _kind: EmbedKind) -> EmbedFuture<'_> {
        Box::pin(async move {
            let mut body = serde_json::json!({ "input": texts });
            if let Some(m) = &self.model {
                body["model"] = m.clone().into();
            }
            let mut r = self.http.post(&self.url).json(&body);
            r = match &self.auth {
                ChatAuth::None => r,
                ChatAuth::Bearer(k) => r.bearer_auth(k),
                ChatAuth::AzureKey(k) => r.header("api-key", k),
                ChatAuth::Entra(e) => r.bearer_auth(e.token().await?),
            };
            let res = r.send().await.map_err(http_error)?;
            let status = res.status();
            let v: serde_json::Value = res.json().await.map_err(http_error)?;
            if !status.is_success() {
                let msg = v["error"]["message"].as_str().unwrap_or("request failed");
                return Err(LlmError::Provider(format!("{status}: {msg}")));
            }
            // In input order, whatever order the server lists them in.
            let mut data: Vec<(u64, serde_json::Value)> = v["data"]
                .as_array()
                .map(|d| {
                    d.iter()
                        .map(|e| (e["index"].as_u64().unwrap_or(0), e["embedding"].clone()))
                        .collect()
                })
                .unwrap_or_default();
            data.sort_by_key(|(i, _)| *i);
            let rows = serde_json::Value::Array(data.into_iter().map(|(_, e)| e).collect());
            vectors(&rows, texts.len())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_are_checked_and_scaled() {
        let v = vectors(&serde_json::json!([[3.0, 4.0], [0.0, 2.0]]), 2).unwrap();
        assert_eq!(v, vec![vec![0.6, 0.8], vec![0.0, 1.0]]);
        assert!((similarity(&v[0], &v[0]) - 1.0).abs() < 1e-6);
        assert_eq!(similarity(&v[0], &[1.0]), 0.0);
        for bad in [
            serde_json::json!([[1.0]]),
            serde_json::json!([[0.0, 0.0], [1.0, 0.0]]),
            serde_json::json!([["x"], [1.0]]),
            serde_json::json!({"data": []}),
        ] {
            assert!(vectors(&bad, 2).is_err(), "{bad}");
        }
    }
}
