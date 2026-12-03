//! Model providers (doc 03 §9). The copilot needs one capability: a
//! completion that returns JSON. Providers are configured per deployment
//! (`RDL_AI__*`); tenants opt in through their AI policy (US-10.6).

use serde::Deserialize;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct LlmRequest {
    /// Instructions (trusted, ours).
    pub system: String,
    /// The user turn: question plus data context (untrusted parts are fenced).
    pub user: String,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LlmResponse {
    pub text: String,
    pub model: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("the AI provider is not configured")]
    Disabled,
    #[error("the AI provider failed: {0}")]
    Provider(String),
    #[error("the AI provider did not answer in time")]
    Timeout,
}

pub type LlmFuture<'a> = Pin<Box<dyn Future<Output = Result<LlmResponse, LlmError>> + Send + 'a>>;

pub trait LlmProvider: Send + Sync {
    fn complete(&self, req: LlmRequest) -> LlmFuture<'_>;
    /// For the trace and the UI ("anthropic:…", "openai-compatible:…").
    fn name(&self) -> String;
}

/// Which provider the deployment uses.
#[derive(Clone, Default, Deserialize, PartialEq)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum AiSettings {
    #[default]
    Disabled,
    /// Anthropic Messages API.
    Anthropic {
        api_key: String,
        /// e.g. `claude-sonnet-5-5`.
        model: String,
        #[serde(default = "anthropic_base")]
        base_url: String,
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
    },
    /// Any OpenAI-compatible chat-completions endpoint (vLLM, Ollama, a
    /// private deployment) — the option for institutions that keep data
    /// in-house (doc 03 §9, sensitive institutional data).
    OpenaiCompatible {
        base_url: String,
        model: String,
        #[serde(default)]
        api_key: Option<String>,
        /// For search by meaning (TD-068), e.g. `text-embedding-3-small`; unset = search by words only.
        #[serde(default)]
        embedding_model: Option<String>,
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
    },
    /// AWS Bedrock through the Converse API (EN-4.1, TD-054): Claude, Llama,
    /// Mistral, Titan and others with one request shape.
    Bedrock {
        /// e.g. `eu-central-1`.
        region: String,
        /// Model or inference profile id, e.g. `eu.anthropic.claude-sonnet-4-5-20250929-v1:0`.
        model: String,
        /// A Bedrock API key; unset = AWS credentials (IRSA, instance role, environment).
        #[serde(default)]
        api_key: Option<String>,
        /// Override the regional endpoint (a VPC endpoint, say).
        #[serde(default)]
        endpoint: Option<String>,
        /// For search by meaning (TD-068), e.g. `amazon.titan-embed-text-v2:0` or `cohere.embed-multilingual-v3`.
        #[serde(default)]
        embedding_model: Option<String>,
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
    },
    /// Google Vertex AI with the pod's Google identity (workload identity or
    /// a service account key in `GOOGLE_APPLICATION_CREDENTIALS`).
    Vertex {
        #[serde(flatten)]
        vertex: VertexSettings,
        /// For search by meaning (TD-068), e.g. `text-embedding-005` or `gemini-embedding-001`.
        #[serde(default)]
        embedding_model: Option<String>,
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
    },
    /// Azure OpenAI (EN-4.3, TD-054): a deployment of a model in an Azure resource.
    AzureOpenai {
        /// e.g. `https://my-resource.openai.azure.com`.
        endpoint: String,
        /// The deployment name chosen in Azure.
        deployment: String,
        #[serde(default = "azure_api_version")]
        api_version: String,
        /// An API key; unset = Entra ID through Azure Workload Identity.
        #[serde(default)]
        api_key: Option<String>,
        /// The deployment of an embedding model, for search by meaning (TD-068).
        #[serde(default)]
        embedding_deployment: Option<String>,
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
    },
}

/// Google Vertex AI (EN-4.2, TD-056): Gemini, or Claude on Vertex.
#[derive(Clone, Deserialize, PartialEq)]
pub struct VertexSettings {
    pub project: String,
    /// e.g. `europe-west4`, or `global`.
    pub location: String,
    /// e.g. `gemini-2.5-pro`, or a Claude model such as `claude-sonnet-4-5@20250929`.
    pub model: String,
    /// Override the endpoint (Private Service Connect, tests).
    #[serde(default)]
    pub endpoint: Option<String>,
}

fn azure_api_version() -> String {
    "2024-10-21".into()
}

fn anthropic_base() -> String {
    "https://api.anthropic.com".into()
}
fn default_timeout() -> u64 {
    120
}

impl std::fmt::Debug for AiSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => f.write_str("Disabled"),
            Self::Anthropic {
                model, base_url, ..
            } => f
                .debug_struct("Anthropic")
                .field("model", model)
                .field("base_url", base_url)
                .field("api_key", &"<redacted>")
                .finish(),
            Self::OpenaiCompatible {
                base_url,
                model,
                api_key,
                ..
            } => f
                .debug_struct("OpenaiCompatible")
                .field("base_url", base_url)
                .field("model", model)
                .field("api_key", &api_key.as_ref().map(|_| "<redacted>"))
                .finish(),
            Self::Bedrock {
                region,
                model,
                api_key,
                endpoint,
                ..
            } => f
                .debug_struct("Bedrock")
                .field("region", region)
                .field("model", model)
                .field("endpoint", endpoint)
                .field("api_key", &api_key.as_ref().map(|_| "<redacted>"))
                .finish(),
            Self::Vertex { vertex, .. } => f
                .debug_struct("Vertex")
                .field("project", &vertex.project)
                .field("location", &vertex.location)
                .field("model", &vertex.model)
                .finish(),
            Self::AzureOpenai {
                endpoint,
                deployment,
                api_version,
                api_key,
                ..
            } => f
                .debug_struct("AzureOpenai")
                .field("endpoint", endpoint)
                .field("deployment", deployment)
                .field("api_version", api_version)
                .field("api_key", &api_key.as_ref().map(|_| "<redacted>"))
                .finish(),
        }
    }
}

/// Names of the deployment's extra providers: `inhouse`, `eu-azure` (lowercase, digits, dashes).
pub fn valid_provider_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
}

impl AiSettings {
    /// What people see: `anthropic:claude-…`, `openai-compatible:llama-…`; None when disabled.
    pub fn label(&self) -> Option<String> {
        match self {
            Self::Disabled => None,
            Self::Anthropic { model, .. } => Some(format!("anthropic:{model}")),
            Self::OpenaiCompatible { model, .. } => Some(format!("openai-compatible:{model}")),
            Self::Bedrock { model, .. } => Some(format!("bedrock:{model}")),
            Self::AzureOpenai { deployment, .. } => Some(format!("azure-openai:{deployment}")),
            Self::Vertex { vertex, .. } => Some(format!("vertex:{}", vertex.model)),
        }
    }

    pub fn build(&self) -> Result<Option<Arc<dyn LlmProvider>>, LlmError> {
        let client = |secs: u64| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(secs))
                .build()
                .map_err(|e| LlmError::Provider(e.to_string()))
        };
        Ok(match self {
            Self::Disabled => None,
            Self::Anthropic {
                api_key,
                model,
                base_url,
                timeout_secs,
            } => Some(Arc::new(Anthropic {
                http: client(*timeout_secs)?,
                api_key: api_key.clone(),
                model: model.clone(),
                base_url: base_url.trim_end_matches('/').to_string(),
            })),
            Self::OpenaiCompatible {
                base_url,
                model,
                api_key,
                timeout_secs,
                ..
            } => Some(Arc::new(OpenAiCompatible {
                http: client(*timeout_secs)?,
                auth: match api_key {
                    Some(k) => ChatAuth::Bearer(k.clone()),
                    None => ChatAuth::None,
                },
                model: model.clone(),
                url: format!("{}/v1/chat/completions", base_url.trim_end_matches('/')),
                label: format!("openai-compatible:{model}"),
            })),
            Self::Bedrock {
                region,
                model,
                api_key,
                endpoint,
                timeout_secs,
                ..
            } => {
                let endpoint = endpoint
                    .clone()
                    .unwrap_or_else(|| format!("https://bedrock-runtime.{region}.amazonaws.com"));
                Some(Arc::new(crate::cloud::Bedrock::new(
                    client(*timeout_secs)?,
                    endpoint.trim_end_matches('/'),
                    region,
                    model,
                    api_key.clone(),
                )?))
            }
            Self::Vertex {
                vertex,
                timeout_secs,
                ..
            } => Some(Arc::new(crate::cloud::Vertex::new(
                client(*timeout_secs)?,
                vertex,
            )?)),
            Self::AzureOpenai {
                endpoint,
                deployment,
                api_version,
                api_key,
                timeout_secs,
                ..
            } => {
                let http = client(*timeout_secs)?;
                let auth = match api_key {
                    Some(k) => ChatAuth::AzureKey(k.clone()),
                    None => ChatAuth::Entra(Arc::new(crate::cloud::Entra::from_env(http.clone())?)),
                };
                Some(Arc::new(OpenAiCompatible {
                    http,
                    auth,
                    model: deployment.clone(),
                    url: crate::cloud::azure_chat_url(endpoint, deployment, api_version)?,
                    label: format!("azure-openai:{deployment}"),
                }))
            }
        })
    }
}

impl AiSettings {
    /// The embedding model for search by meaning (TD-068), when one is set.
    /// Anthropic offers none: search is by words.
    pub fn embedder(&self) -> Result<Option<Arc<dyn crate::embed::Embedder>>, LlmError> {
        let client = |secs: u64| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(secs.min(30)))
                .build()
                .map_err(|e| LlmError::Provider(e.to_string()))
        };
        Ok(match self {
            Self::Disabled | Self::Anthropic { .. } => None,
            Self::OpenaiCompatible {
                base_url,
                api_key,
                embedding_model: Some(m),
                timeout_secs,
                ..
            } => Some(Arc::new(crate::embed::OpenAiEmbeddings {
                http: client(*timeout_secs)?,
                auth: match api_key {
                    Some(k) => ChatAuth::Bearer(k.clone()),
                    None => ChatAuth::None,
                },
                url: format!("{}/v1/embeddings", base_url.trim_end_matches('/')),
                model: Some(m.clone()),
                label: format!("openai-compatible:{m}"),
            })),
            Self::AzureOpenai {
                endpoint,
                api_version,
                api_key,
                embedding_deployment: Some(d),
                timeout_secs,
                ..
            } => {
                let http = client(*timeout_secs)?;
                let auth = match api_key {
                    Some(k) => ChatAuth::AzureKey(k.clone()),
                    None => ChatAuth::Entra(Arc::new(crate::cloud::Entra::from_env(http.clone())?)),
                };
                Some(Arc::new(crate::embed::OpenAiEmbeddings {
                    http,
                    auth,
                    url: crate::cloud::azure_chat_url(endpoint, d, api_version)?.replacen(
                        "/chat/completions?",
                        "/embeddings?",
                        1,
                    ),
                    model: None,
                    label: format!("azure-openai:{d}"),
                }))
            }
            Self::Bedrock {
                region,
                api_key,
                endpoint,
                embedding_model: Some(m),
                timeout_secs,
                ..
            } => {
                let endpoint = endpoint
                    .clone()
                    .unwrap_or_else(|| format!("https://bedrock-runtime.{region}.amazonaws.com"));
                Some(Arc::new(crate::cloud::Bedrock::new(
                    client(*timeout_secs)?,
                    endpoint.trim_end_matches('/'),
                    region,
                    m,
                    api_key.clone(),
                )?))
            }
            Self::Vertex {
                vertex,
                embedding_model: Some(m),
                timeout_secs,
            } => {
                let mut v = vertex.clone();
                v.model = m.clone();
                Some(Arc::new(crate::cloud::Vertex::new(
                    client(*timeout_secs)?,
                    &v,
                )?))
            }
            _ => None,
        })
    }
}

/// How a chat-completions request signs in.
pub(crate) enum ChatAuth {
    None,
    Bearer(String),
    /// Azure OpenAI `api-key` header.
    AzureKey(String),
    /// Azure OpenAI with an Entra ID token (workload identity).
    Entra(Arc<crate::cloud::Entra>),
}

pub(crate) fn http_error(e: reqwest::Error) -> LlmError {
    if e.is_timeout() {
        LlmError::Timeout
    } else {
        LlmError::Provider(e.without_url().to_string())
    }
}

struct Anthropic {
    http: reqwest::Client,
    api_key: String,
    model: String,
    base_url: String,
}

impl LlmProvider for Anthropic {
    fn name(&self) -> String {
        format!("anthropic:{}", self.model)
    }

    fn complete(&self, req: LlmRequest) -> LlmFuture<'_> {
        Box::pin(async move {
            let body = serde_json::json!({
                "model": self.model,
                "max_tokens": req.max_tokens,
                "system": req.system,
                "messages": [{ "role": "user", "content": req.user }],
            });
            let res = self
                .http
                .post(format!("{}/v1/messages", self.base_url))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await
                .map_err(http_error)?;
            let status = res.status();
            let v: serde_json::Value = res.json().await.map_err(http_error)?;
            if !status.is_success() {
                let msg = v["error"]["message"].as_str().unwrap_or("request failed");
                return Err(LlmError::Provider(format!("{status}: {msg}")));
            }
            let text = v["content"]
                .as_array()
                .map(|c| {
                    c.iter()
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("")
                })
                .unwrap_or_default();
            Ok(LlmResponse {
                text,
                model: v["model"].as_str().unwrap_or(&self.model).to_string(),
                input_tokens: v["usage"]["input_tokens"].as_u64().unwrap_or(0) as u32,
                output_tokens: v["usage"]["output_tokens"].as_u64().unwrap_or(0) as u32,
            })
        })
    }
}

/// OpenAI chat completions: OpenAI-compatible servers and Azure OpenAI.
pub(crate) struct OpenAiCompatible {
    pub(crate) http: reqwest::Client,
    pub(crate) auth: ChatAuth,
    pub(crate) model: String,
    pub(crate) url: String,
    pub(crate) label: String,
}

impl LlmProvider for OpenAiCompatible {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn complete(&self, req: LlmRequest) -> LlmFuture<'_> {
        Box::pin(async move {
            let body = serde_json::json!({
                "model": self.model,
                "max_tokens": req.max_tokens,
                "response_format": { "type": "json_object" },
                "messages": [
                    { "role": "system", "content": req.system },
                    { "role": "user", "content": req.user },
                ],
            });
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
            Ok(LlmResponse {
                text: v["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                model: v["model"].as_str().unwrap_or(&self.model).to_string(),
                input_tokens: v["usage"]["prompt_tokens"].as_u64().unwrap_or(0) as u32,
                output_tokens: v["usage"]["completion_tokens"].as_u64().unwrap_or(0) as u32,
            })
        })
    }
}

/// Deterministic provider for tests and evaluations: answers from a script,
/// keeping every request it saw.
#[derive(Default)]
pub struct Scripted {
    replies: Mutex<std::collections::VecDeque<String>>,
    pub seen: Mutex<Vec<LlmRequest>>,
}

impl Scripted {
    pub fn new(replies: impl IntoIterator<Item = String>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into_iter().collect()),
            seen: Mutex::default(),
        })
    }
}

impl LlmProvider for Scripted {
    fn name(&self) -> String {
        "scripted".into()
    }

    fn complete(&self, req: LlmRequest) -> LlmFuture<'_> {
        let reply = self
            .replies
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop_front();
        self.seen
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(req.clone());
        Box::pin(async move {
            let text = reply.ok_or_else(|| LlmError::Provider("script exhausted".into()))?;
            Ok(LlmResponse {
                input_tokens: (req.system.len() + req.user.len()) as u32 / 4,
                output_tokens: text.len() as u32 / 4,
                text,
                model: "scripted".into(),
            })
        })
    }
}

/// The first JSON object in a model reply (tolerates code fences and prose).
pub fn extract_json(text: &str) -> Option<serde_json::Value> {
    let start = text.find('{')?;
    let mut depth = 0i32;
    let (mut in_str, mut esc) = (false, false);
    for (i, c) in text[start..].char_indices() {
        if in_str {
            match c {
                _ if esc => esc = false,
                '\\' => esc = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&text[start..start + i + 1]).ok();
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_found_in_fenced_or_chatty_replies() {
        assert_eq!(extract_json("```json\n{\"a\": 1}\n```").unwrap()["a"], 1);
        assert_eq!(
            extract_json("Sure! {\"s\": \"a } b {\", \"n\": {\"x\": 2}} trailing").unwrap()["n"]["x"],
            2
        );
        assert!(extract_json("no json here").is_none());
        assert!(extract_json("{\"unterminated\": ").is_none());
    }

    #[test]
    fn keys_never_appear_in_debug_output() {
        let s = AiSettings::Anthropic {
            api_key: "sk-secret-value".into(),
            model: "m".into(),
            base_url: anthropic_base(),
            timeout_secs: 5,
        };
        assert!(!format!("{s:?}").contains("sk-secret-value"));
    }
}
