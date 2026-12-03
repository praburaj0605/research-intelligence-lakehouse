//! Cloud model services (EN-4.1, EN-4.3, TD-054): AWS Bedrock through the
//! Converse API, and Entra ID sign-in for Azure OpenAI. Signing and AWS
//! credential discovery reuse object_store's (already a dependency through
//! storage), so no cloud SDK is added.

use crate::provider::{LlmError, LlmFuture, LlmProvider, LlmRequest, LlmResponse, http_error};
use object_store::aws::{AwsAuthorizer, AwsCredentialProvider};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Bedrock model ids contain `:` and inference profile ARNs `/`: one path segment.
const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub(crate) struct Bedrock {
    http: reqwest::Client,
    /// The regional endpoint, without a trailing slash.
    base: String,
    url: String,
    region: String,
    model: String,
    auth: BedrockAuth,
}

enum BedrockAuth {
    /// A Bedrock API key (bearer).
    ApiKey(String),
    /// SigV4 with credentials from the AWS chain (web identity, container or
    /// instance role, environment).
    SigV4(AwsCredentialProvider),
}

impl Bedrock {
    pub(crate) fn new(
        http: reqwest::Client,
        endpoint: &str,
        region: &str,
        model: &str,
        api_key: Option<String>,
    ) -> Result<Self, LlmError> {
        let auth = match api_key {
            Some(k) => BedrockAuth::ApiKey(k),
            None => BedrockAuth::SigV4(aws_credentials(region)?),
        };
        Ok(Self {
            http,
            base: endpoint.to_string(),
            url: format!(
                "{endpoint}/model/{}/converse",
                percent_encoding::utf8_percent_encode(model, SEGMENT)
            ),
            region: region.to_string(),
            model: model.to_string(),
            auth,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_credentials(
        http: reqwest::Client,
        endpoint: &str,
        region: &str,
        model: &str,
        key: &str,
        secret: &str,
    ) -> Self {
        let cred = object_store::aws::AwsCredential {
            key_id: key.into(),
            secret_key: secret.into(),
            token: None,
        };
        let provider: AwsCredentialProvider =
            std::sync::Arc::new(object_store::client::StaticCredentialProvider::new(cred));
        Self {
            http,
            base: endpoint.to_string(),
            url: format!(
                "{endpoint}/model/{}/converse",
                percent_encoding::utf8_percent_encode(model, SEGMENT)
            ),
            region: region.into(),
            model: model.into(),
            auth: BedrockAuth::SigV4(provider),
        }
    }
}

/// The AWS credential chain, as object_store's S3 client resolves it.
pub(crate) fn aws_credentials(region: &str) -> Result<AwsCredentialProvider, LlmError> {
    let s3 = object_store::aws::AmazonS3Builder::from_env()
        .with_region(region)
        .with_bucket_name("rdl-credentials-only")
        .build()
        .map_err(|e| LlmError::Provider(format!("AWS credentials: {e}")))?;
    Ok(s3.credentials().clone())
}

impl Bedrock {
    /// A JSON POST, signed with the API key or SigV4; an error status is an error.
    async fn post(&self, url: &str, body: Vec<u8>) -> Result<serde_json::Value, LlmError> {
        let mut r = self
            .http
            .post(url)
            .header("content-type", "application/json");
        match &self.auth {
            BedrockAuth::ApiKey(k) => r = r.bearer_auth(k),
            BedrockAuth::SigV4(provider) => {
                let cred = provider
                    .get_credential()
                    .await
                    .map_err(|e| LlmError::Provider(format!("AWS credentials: {e}")))?;
                let mut signed = http::Request::builder()
                    .method("POST")
                    .uri(url)
                    .header("content-type", "application/json")
                    .body(object_store::client::HttpRequestBody::from(body.clone()))
                    .map_err(|e| LlmError::Provider(e.to_string()))?;
                AwsAuthorizer::new(&cred, "bedrock", &self.region)
                    .try_authorize(&mut signed, None)
                    .map_err(|e| LlmError::Provider(format!("signing: {e}")))?;
                for (k, v) in signed.headers() {
                    r = r.header(k, v);
                }
            }
        }
        let res = r.body(body).send().await.map_err(http_error)?;
        let status = res.status();
        let v: serde_json::Value = res.json().await.map_err(http_error)?;
        if !status.is_success() {
            let msg = v["message"]
                .as_str()
                .or(v["Message"].as_str())
                .unwrap_or("request failed");
            return Err(LlmError::Provider(format!("{status}: {msg}")));
        }
        Ok(v)
    }
}

impl LlmProvider for Bedrock {
    fn name(&self) -> String {
        format!("bedrock:{}", self.model)
    }

    fn complete(&self, req: LlmRequest) -> LlmFuture<'_> {
        Box::pin(async move {
            let body = serde_json::to_vec(&serde_json::json!({
                "system": [{ "text": req.system }],
                "messages": [{ "role": "user", "content": [{ "text": req.user }] }],
                "inferenceConfig": { "maxTokens": req.max_tokens },
            }))
            .map_err(|e| LlmError::Provider(e.to_string()))?;
            let v = self.post(&self.url, body).await?;
            let text = v["output"]["message"]["content"]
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
                model: self.model.clone(),
                input_tokens: v["usage"]["inputTokens"].as_u64().unwrap_or(0) as u32,
                output_tokens: v["usage"]["outputTokens"].as_u64().unwrap_or(0) as u32,
            })
        })
    }
}

/// Google Vertex AI (EN-4.2, TD-056). Gemini models use `generateContent`;
/// Claude models (`claude-…`) use Anthropic's Messages format via `rawPredict`.
/// Tokens come from the Google credential chain (GKE workload identity,
/// a service account key, or the metadata server).
pub(crate) struct Vertex {
    http: reqwest::Client,
    /// `{host}/v1/projects/{project}/locations/{location}`.
    prefix: String,
    url: String,
    anthropic: bool,
    model: String,
    auth: VertexAuth,
}

enum VertexAuth {
    Google(object_store::gcp::GcpCredentialProvider),
    #[cfg(test)]
    Static(String),
}

impl Vertex {
    pub(crate) fn new(
        http: reqwest::Client,
        v: &crate::provider::VertexSettings,
    ) -> Result<Self, LlmError> {
        let gcs = object_store::gcp::GoogleCloudStorageBuilder::from_env()
            .with_bucket_name("rdl-credentials-only")
            .build()
            .map_err(|e| LlmError::Provider(format!("Google credentials: {e}")))?;
        let mut me = Self::with_auth(http, v, VertexAuth::Google(gcs.credentials().clone()))?;
        me.model = v.model.clone();
        Ok(me)
    }

    fn with_auth(
        http: reqwest::Client,
        v: &crate::provider::VertexSettings,
        auth: VertexAuth,
    ) -> Result<Self, LlmError> {
        let ok = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b))
        };
        if !ok(&v.project) || !ok(&v.location) || !ok(&v.model) {
            return Err(LlmError::Provider(
                "vertex: invalid project, location or model".into(),
            ));
        }
        let host = match &v.endpoint {
            Some(e) => e.trim_end_matches('/').to_string(),
            None if v.location == "global" => "https://aiplatform.googleapis.com".into(),
            None => format!("https://{}-aiplatform.googleapis.com", v.location),
        };
        let anthropic = v.model.starts_with("claude");
        let (publisher, method) = if anthropic {
            ("anthropic", "rawPredict")
        } else {
            ("google", "generateContent")
        };
        let prefix = format!("{host}/v1/projects/{}/locations/{}", v.project, v.location);
        Ok(Self {
            http,
            url: format!(
                "{prefix}/publishers/{publisher}/models/{}:{method}",
                v.model
            ),
            prefix,
            anthropic,
            model: v.model.clone(),
            auth,
        })
    }

    async fn token(&self) -> Result<String, LlmError> {
        match &self.auth {
            VertexAuth::Google(p) => Ok(p
                .get_credential()
                .await
                .map_err(|e| LlmError::Provider(format!("Google credentials: {e}")))?
                .bearer
                .clone()),
            #[cfg(test)]
            VertexAuth::Static(t) => Ok(t.clone()),
        }
    }
}

impl LlmProvider for Vertex {
    fn name(&self) -> String {
        format!("vertex:{}", self.model)
    }

    fn complete(&self, req: LlmRequest) -> LlmFuture<'_> {
        Box::pin(async move {
            let body = if self.anthropic {
                serde_json::json!({
                    "anthropic_version": "vertex-2023-10-16",
                    "max_tokens": req.max_tokens,
                    "system": req.system,
                    "messages": [{ "role": "user", "content": req.user }],
                })
            } else {
                serde_json::json!({
                    "systemInstruction": { "parts": [{ "text": req.system }] },
                    "contents": [{ "role": "user", "parts": [{ "text": req.user }] }],
                    "generationConfig": { "maxOutputTokens": req.max_tokens, "responseMimeType": "application/json" },
                })
            };
            let res = self
                .http
                .post(&self.url)
                .bearer_auth(self.token().await?)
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
            let join = |parts: &serde_json::Value| {
                parts
                    .as_array()
                    .map(|c| {
                        c.iter()
                            .filter_map(|b| b["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("")
                    })
                    .unwrap_or_default()
            };
            let (text, input, output) = if self.anthropic {
                (
                    join(&v["content"]),
                    &v["usage"]["input_tokens"],
                    &v["usage"]["output_tokens"],
                )
            } else {
                (
                    join(&v["candidates"][0]["content"]["parts"]),
                    &v["usageMetadata"]["promptTokenCount"],
                    &v["usageMetadata"]["candidatesTokenCount"],
                )
            };
            Ok(LlmResponse {
                text,
                model: self.model.clone(),
                input_tokens: input.as_u64().unwrap_or(0) as u32,
                output_tokens: output.as_u64().unwrap_or(0) as u32,
            })
        })
    }
}

/// Bedrock embeddings (TD-068): Cohere models take a batch, Titan one text a call.
impl crate::embed::Embedder for Bedrock {
    fn name(&self) -> String {
        format!("bedrock:{}", self.model)
    }

    fn embed(
        &self,
        texts: Vec<String>,
        kind: crate::embed::EmbedKind,
    ) -> crate::embed::EmbedFuture<'_> {
        Box::pin(async move {
            let url = format!(
                "{}/model/{}/invoke",
                self.base,
                percent_encoding::utf8_percent_encode(&self.model, SEGMENT)
            );
            let encode = |v: &serde_json::Value| {
                serde_json::to_vec(v).map_err(|e| LlmError::Provider(e.to_string()))
            };
            if self.model.starts_with("cohere.") {
                let input_type = match kind {
                    crate::embed::EmbedKind::Document => "search_document",
                    crate::embed::EmbedKind::Query => "search_query",
                };
                let v = self
                    .post(
                        &url,
                        encode(&serde_json::json!({ "texts": texts, "input_type": input_type }))?,
                    )
                    .await?;
                return crate::embed::vectors(&v["embeddings"], texts.len());
            }
            let mut out = Vec::with_capacity(texts.len());
            for t in texts {
                let v = self
                    .post(&url, encode(&serde_json::json!({ "inputText": t }))?)
                    .await?;
                out.extend(crate::embed::vectors(
                    &serde_json::json!([v["embedding"]]),
                    1,
                )?);
            }
            Ok(out)
        })
    }
}

/// Vertex embeddings (TD-068) through `predict` (`text-embedding-005`, `gemini-embedding-001`).
impl crate::embed::Embedder for Vertex {
    fn name(&self) -> String {
        format!("vertex:{}", self.model)
    }

    fn embed(
        &self,
        texts: Vec<String>,
        kind: crate::embed::EmbedKind,
    ) -> crate::embed::EmbedFuture<'_> {
        Box::pin(async move {
            let task = match kind {
                crate::embed::EmbedKind::Document => "RETRIEVAL_DOCUMENT",
                crate::embed::EmbedKind::Query => "RETRIEVAL_QUERY",
            };
            let instances: Vec<serde_json::Value> = texts
                .iter()
                .map(|t| serde_json::json!({ "content": t, "task_type": task }))
                .collect();
            let res = self
                .http
                .post(format!(
                    "{}/publishers/google/models/{}:predict",
                    self.prefix, self.model
                ))
                .bearer_auth(self.token().await?)
                .json(&serde_json::json!({ "instances": instances }))
                .send()
                .await
                .map_err(http_error)?;
            let status = res.status();
            let v: serde_json::Value = res.json().await.map_err(http_error)?;
            if !status.is_success() {
                let msg = v["error"]["message"].as_str().unwrap_or("request failed");
                return Err(LlmError::Provider(format!("{status}: {msg}")));
            }
            let values: Vec<serde_json::Value> = v["predictions"]
                .as_array()
                .map(|p| {
                    p.iter()
                        .map(|x| x["embeddings"]["values"].clone())
                        .collect()
                })
                .unwrap_or_default();
            crate::embed::vectors(&serde_json::Value::Array(values), texts.len())
        })
    }
}

/// `{endpoint}/openai/deployments/{deployment}/chat/completions?api-version=…`.
pub(crate) fn azure_chat_url(
    endpoint: &str,
    deployment: &str,
    api_version: &str,
) -> Result<String, LlmError> {
    let bad = |f: &str| Err(LlmError::Provider(format!("azure_openai: invalid {f}")));
    let ok_name = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    if !endpoint.starts_with("https://") && !endpoint.starts_with("http://127.0.0.1") {
        return bad("endpoint (https required)");
    }
    if !ok_name(deployment) {
        return bad("deployment");
    }
    if !ok_name(api_version) {
        return bad("api_version");
    }
    Ok(format!(
        "{}/openai/deployments/{deployment}/chat/completions?api-version={api_version}",
        endpoint.trim_end_matches('/')
    ))
}

/// Entra ID tokens for Azure OpenAI through Azure Workload Identity: the
/// pod's federated token is exchanged for an access token, cached until
/// shortly before it expires.
pub(crate) struct Entra {
    http: reqwest::Client,
    token_url: String,
    scope: &'static str,
    client_id: String,
    token_file: String,
    cached: Mutex<Option<(String, Instant)>>,
}

const COGNITIVE_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

impl Entra {
    /// From the variables the workload identity webhook sets on the pod.
    pub(crate) fn from_env(http: reqwest::Client) -> Result<Self, LlmError> {
        Self::from_env_for(http, COGNITIVE_SCOPE)
    }

    /// For another Entra-protected service (Key Vault: `https://vault.azure.net/.default`).
    pub(crate) fn from_env_for(
        http: reqwest::Client,
        scope: &'static str,
    ) -> Result<Self, LlmError> {
        let var = |k: &str| {
            std::env::var(k).map_err(|_| {
                LlmError::Provider(format!(
                    "azure_openai without api_key needs Azure Workload Identity ({k} is not set)"
                ))
            })
        };
        let authority = std::env::var("AZURE_AUTHORITY_HOST")
            .unwrap_or_else(|_| "https://login.microsoftonline.com/".into());
        let mut e = Self::new(
            http,
            &authority,
            &var("AZURE_TENANT_ID")?,
            &var("AZURE_CLIENT_ID")?,
            &var("AZURE_FEDERATED_TOKEN_FILE")?,
        );
        e.scope = scope;
        Ok(e)
    }

    pub(crate) fn new(
        http: reqwest::Client,
        authority: &str,
        tenant: &str,
        client_id: &str,
        token_file: &str,
    ) -> Self {
        Self {
            http,
            token_url: format!(
                "{}/{tenant}/oauth2/v2.0/token",
                authority.trim_end_matches('/')
            ),
            scope: COGNITIVE_SCOPE,
            client_id: client_id.into(),
            token_file: token_file.into(),
            cached: Mutex::new(None),
        }
    }

    pub(crate) async fn token(&self) -> Result<String, LlmError> {
        let mut cached = self.cached.lock().await;
        if let Some((t, until)) = cached.as_ref()
            && Instant::now() < *until
        {
            return Ok(t.clone());
        }
        // The webhook rotates this file; read it each time a token is needed.
        let assertion = tokio::fs::read_to_string(&self.token_file)
            .await
            .map_err(|e| LlmError::Provider(format!("workload identity token: {e}")))?;
        let res = self
            .http
            .post(&self.token_url)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.client_id.as_str()),
                ("scope", self.scope),
                (
                    "client_assertion_type",
                    "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
                ),
                ("client_assertion", assertion.trim()),
            ]))
            .send()
            .await
            .map_err(http_error)?;
        let status = res.status();
        let v: serde_json::Value = res.json().await.map_err(http_error)?;
        let Some(token) = v["access_token"].as_str().filter(|_| status.is_success()) else {
            let msg = v["error_description"]
                .as_str()
                .or(v["error"].as_str())
                .unwrap_or("no token");
            return Err(LlmError::Provider(format!(
                "Entra ID sign-in failed: {msg}"
            )));
        };
        let lifetime = v["expires_in"].as_u64().unwrap_or(300);
        // Renew five minutes early (or halfway, for short-lived tokens).
        let until =
            Instant::now() + Duration::from_secs(lifetime.saturating_sub(300).max(lifetime / 2));
        *cached = Some((token.to_string(), until));
        Ok(token.to_string())
    }
}

/// `application/x-www-form-urlencoded`.
fn form(fields: &[(&str, &str)]) -> String {
    let enc = |v: &str| percent_encoding::utf8_percent_encode(v, SEGMENT).to_string();
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::provider::{ChatAuth, OpenAiCompatible};
    use axum::body::Bytes;
    use axum::http::HeaderMap;
    use std::sync::{Arc, Mutex as StdMutex};

    type Seen = Arc<StdMutex<Vec<(String, HeaderMap, Bytes)>>>;

    /// A server that records every request and answers with `reply`.
    async fn server(reply: serde_json::Value, status: u16) -> (String, Seen) {
        let seen: Seen = Default::default();
        let s2 = seen.clone();
        let app = axum::Router::new().fallback(move |req: axum::extract::Request| {
            let (seen, reply) = (s2.clone(), reply.clone());
            async move {
                let pq = req
                    .uri()
                    .path_and_query()
                    .map(|p| p.to_string())
                    .unwrap_or_default();
                let headers = req.headers().clone();
                let body = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                seen.lock().unwrap().push((pq, headers, body));
                (
                    axum::http::StatusCode::from_u16(status).unwrap(),
                    axum::Json(reply),
                )
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, seen)
    }

    fn req() -> LlmRequest {
        LlmRequest {
            system: "be brief".into(),
            user: "hello".into(),
            max_tokens: 64,
        }
    }

    fn converse_reply() -> serde_json::Value {
        serde_json::json!({
            "output": { "message": { "role": "assistant", "content": [{ "text": "{\"a\":" }, { "text": "1}" }] } },
            "usage": { "inputTokens": 12, "outputTokens": 3 }, "stopReason": "end_turn"
        })
    }

    #[tokio::test]
    async fn bedrock_signs_converse_requests_with_sigv4() {
        let (url, seen) = server(converse_reply(), 200).await;
        let model = "eu.anthropic.claude-sonnet-4-5-20250929-v1:0";
        let b = Bedrock::with_credentials(
            reqwest::Client::new(),
            &url,
            "eu-central-1",
            model,
            "AKIDTEST",
            "secret",
        );
        let r = b.complete(req()).await.unwrap();
        assert_eq!(
            (r.text.as_str(), r.input_tokens, r.output_tokens),
            ("{\"a\":1}", 12, 3)
        );
        assert_eq!(b.name(), format!("bedrock:{model}"));

        let (path, h, body) = seen.lock().unwrap()[0].clone();
        // The model id is one percent-encoded path segment.
        assert_eq!(
            path,
            "/model/eu.anthropic.claude-sonnet-4-5-20250929-v1%3A0/converse"
        );
        let auth = h["authorization"].to_str().unwrap();
        assert!(
            auth.starts_with("AWS4-HMAC-SHA256 Credential=AKIDTEST/"),
            "{auth}"
        );
        assert!(
            auth.contains("/eu-central-1/bedrock/aws4_request"),
            "{auth}"
        );
        assert!(
            auth.contains("SignedHeaders=") && auth.contains("Signature="),
            "{auth}"
        );
        assert!(h.contains_key("x-amz-date"));
        // What was signed is what was sent.
        use sha2::Digest;
        assert_eq!(
            h["x-amz-content-sha256"].to_str().unwrap(),
            hex::encode(sha2::Sha256::digest(&body))
        );
        let sent: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(sent["system"][0]["text"], "be brief");
        assert_eq!(sent["messages"][0]["content"][0]["text"], "hello");
        assert_eq!(sent["inferenceConfig"]["maxTokens"], 64);
    }

    #[tokio::test]
    async fn bedrock_api_keys_and_errors() {
        let (url, seen) = server(converse_reply(), 200).await;
        let b = Bedrock::new(
            reqwest::Client::new(),
            &url,
            "us-east-1",
            "meta.llama3-70b-instruct-v1:0",
            Some("bedrock-key".into()),
        )
        .unwrap();
        b.complete(req()).await.unwrap();
        let h = seen.lock().unwrap()[0].1.clone();
        assert_eq!(h["authorization"], "Bearer bedrock-key");
        assert!(
            !h.contains_key("x-amz-date"),
            "an API key is not SigV4-signed"
        );

        let (url, _) = server(
            serde_json::json!({ "message": "The provided model identifier is invalid." }),
            400,
        )
        .await;
        let b = Bedrock::new(
            reqwest::Client::new(),
            &url,
            "us-east-1",
            "nope",
            Some("k".into()),
        )
        .unwrap();
        let e = b.complete(req()).await.unwrap_err().to_string();
        assert!(
            e.contains("400") && e.contains("model identifier is invalid"),
            "{e}"
        );
    }

    fn chat_reply() -> serde_json::Value {
        serde_json::json!({ "model": "gpt-4o", "choices": [{ "message": { "content": "{}" } }], "usage": { "prompt_tokens": 5, "completion_tokens": 1 } })
    }

    #[tokio::test]
    async fn azure_openai_uses_the_deployment_url_and_api_key() {
        let (url, seen) = server(chat_reply(), 200).await;
        let p = OpenAiCompatible {
            http: reqwest::Client::new(),
            auth: ChatAuth::AzureKey("az-key".into()),
            model: "research-gpt".into(),
            url: azure_chat_url(&url, "research-gpt", "2024-10-21").unwrap(),
            label: "azure-openai:research-gpt".into(),
        };
        let r = p.complete(req()).await.unwrap();
        assert_eq!((r.input_tokens, r.output_tokens), (5, 1));
        let (path, h, _) = seen.lock().unwrap()[0].clone();
        assert_eq!(
            path,
            "/openai/deployments/research-gpt/chat/completions?api-version=2024-10-21"
        );
        assert_eq!(h["api-key"], "az-key");
        assert!(!h.contains_key("authorization"));
    }

    #[tokio::test]
    async fn entra_tokens_come_from_workload_identity_and_are_cached() {
        let (idp, idp_seen) = server(serde_json::json!({ "access_token": "entra-tok", "expires_in": 3600, "token_type": "Bearer" }), 200).await;
        let (chat, chat_seen) = server(chat_reply(), 200).await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("token");
        std::fs::write(&file, "federated.jwt.value\n").unwrap();
        let http = reqwest::Client::new();
        let entra = Arc::new(Entra::new(
            http.clone(),
            &format!("{idp}/"),
            "tenant-1",
            "client-1",
            file.to_str().unwrap(),
        ));
        let p = OpenAiCompatible {
            http,
            auth: ChatAuth::Entra(entra),
            model: "d".into(),
            url: azure_chat_url(&chat, "d", "2024-10-21").unwrap(),
            label: "azure-openai:d".into(),
        };
        p.complete(req()).await.unwrap();
        p.complete(req()).await.unwrap();

        let idp_seen = idp_seen.lock().unwrap().clone();
        assert_eq!(idp_seen.len(), 1, "the token is cached");
        let (path, _, body) = &idp_seen[0];
        assert_eq!(path, "/tenant-1/oauth2/v2.0/token");
        let form = String::from_utf8(body.to_vec()).unwrap();
        for part in [
            "grant_type=client_credentials",
            "client_id=client-1",
            "client_assertion=federated.jwt.value",
            "scope=https%3A%2F%2Fcognitiveservices.azure.com%2F.default",
            "client_assertion_type=urn%3Aietf%3Aparams%3Aoauth%3Aclient-assertion-type%3Ajwt-bearer",
        ] {
            assert!(form.split('&').any(|p| p == part), "{part} in {form}");
        }
        let chats = chat_seen.lock().unwrap();
        assert_eq!(chats.len(), 2);
        assert!(chats.iter().all(
            |(_, h, _)| h["authorization"] == "Bearer entra-tok" && !h.contains_key("api-key")
        ));
    }

    #[tokio::test]
    async fn entra_errors_are_readable() {
        let (idp, _) = server(serde_json::json!({ "error": "invalid_client", "error_description": "AADSTS700016: application not found" }), 400).await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("token");
        std::fs::write(&file, "jwt").unwrap();
        let e = Entra::new(
            reqwest::Client::new(),
            &idp,
            "t",
            "c",
            file.to_str().unwrap(),
        )
        .token()
        .await
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("Entra ID sign-in failed") && e.contains("AADSTS700016"),
            "{e}"
        );
    }

    #[test]
    fn azure_urls_are_checked() {
        assert!(
            azure_chat_url("https://r.openai.azure.com/", "gpt-4o", "2024-10-21")
                .unwrap()
                .starts_with("https://r.openai.azure.com/openai/")
        );
        assert!(
            azure_chat_url("http://r.openai.azure.com", "gpt-4o", "2024-10-21").is_err(),
            "plain http"
        );
        for bad in ["", "a/b", "a?x=1", "a b", "../x"] {
            assert!(
                azure_chat_url("https://r.openai.azure.com", bad, "2024-10-21").is_err(),
                "{bad:?}"
            );
        }
        assert!(azure_chat_url("https://r.openai.azure.com", "d", "2024-10-21&x=1").is_err());
    }

    fn vertex(url: &str, model: &str) -> Vertex {
        let v = crate::provider::VertexSettings {
            project: "uni-research".into(),
            location: "europe-west4".into(),
            model: model.into(),
            endpoint: Some(url.into()),
        };
        Vertex::with_auth(
            reqwest::Client::new(),
            &v,
            VertexAuth::Static("g-token".into()),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn vertex_gemini_and_claude() {
        let gemini = serde_json::json!({ "candidates": [{ "content": { "parts": [{ "text": "{}" }] } }], "usageMetadata": { "promptTokenCount": 7, "candidatesTokenCount": 2 } });
        let (url, seen) = server(gemini, 200).await;
        let r = vertex(&url, "gemini-2.5-pro")
            .complete(req())
            .await
            .unwrap();
        assert_eq!(
            (r.text.as_str(), r.input_tokens, r.output_tokens),
            ("{}", 7, 2)
        );
        let (path, h, body) = seen.lock().unwrap()[0].clone();
        assert_eq!(
            path,
            "/v1/projects/uni-research/locations/europe-west4/publishers/google/models/gemini-2.5-pro:generateContent"
        );
        assert_eq!(h["authorization"], "Bearer g-token");
        let b: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "be brief");
        assert_eq!(b["generationConfig"]["maxOutputTokens"], 64);

        let claude = serde_json::json!({ "content": [{ "type": "text", "text": "ok" }], "usage": { "input_tokens": 9, "output_tokens": 1 } });
        let (url, seen) = server(claude, 200).await;
        let r = vertex(&url, "claude-sonnet-4-5@20250929")
            .complete(req())
            .await
            .unwrap();
        assert_eq!((r.text.as_str(), r.input_tokens), ("ok", 9));
        let (path, _, body) = seen.lock().unwrap()[0].clone();
        assert_eq!(
            path,
            "/v1/projects/uni-research/locations/europe-west4/publishers/anthropic/models/claude-sonnet-4-5@20250929:rawPredict"
        );
        let b: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(b["anthropic_version"], "vertex-2023-10-16");
        assert!(b.get("model").is_none());
    }

    #[tokio::test]
    async fn embeddings_on_bedrock_vertex_and_azure() {
        use crate::embed::{EmbedKind, Embedder};
        // Titan: one text a call.
        let (url, seen) = server(serde_json::json!({ "embedding": [3.0, 4.0] }), 200).await;
        let b = Bedrock::new(
            reqwest::Client::new(),
            &url,
            "eu-central-1",
            "amazon.titan-embed-text-v2:0",
            Some("k".into()),
        )
        .unwrap();
        let v = b
            .embed(vec!["a".into(), "b".into()], EmbedKind::Document)
            .await
            .unwrap();
        assert_eq!(v, vec![vec![0.6, 0.8], vec![0.6, 0.8]]);
        let calls = seen.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "/model/amazon.titan-embed-text-v2%3A0/invoke");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&calls[1].2).unwrap(),
            serde_json::json!({ "inputText": "b" })
        );
        // Cohere: a batch, with the query/document type.
        let (url, seen) = server(serde_json::json!({ "embeddings": [[1.0, 0.0]] }), 200).await;
        let b = Bedrock::new(
            reqwest::Client::new(),
            &url,
            "eu-central-1",
            "cohere.embed-multilingual-v3",
            Some("k".into()),
        )
        .unwrap();
        b.embed(vec!["q".into()], EmbedKind::Query).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&seen.lock().unwrap()[0].2).unwrap();
        assert_eq!(
            body,
            serde_json::json!({ "texts": ["q"], "input_type": "search_query" })
        );
        // Vertex predict.
        let (url, seen) = server(
            serde_json::json!({ "predictions": [{ "embeddings": { "values": [0.0, 2.0] } }] }),
            200,
        )
        .await;
        let v = vertex(&url, "text-embedding-005")
            .embed(vec!["x".into()], EmbedKind::Document)
            .await
            .unwrap();
        assert_eq!(v, vec![vec![0.0, 1.0]]);
        let (path, h, body) = seen.lock().unwrap()[0].clone();
        assert_eq!(
            path,
            "/v1/projects/uni-research/locations/europe-west4/publishers/google/models/text-embedding-005:predict"
        );
        assert_eq!(h["authorization"], "Bearer g-token");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["instances"][0]["task_type"],
            "RETRIEVAL_DOCUMENT"
        );
        // Azure: the embedding deployment's URL and the api-key header; a wrong count is an error.
        let (url, seen) = server(
            serde_json::json!({ "data": [{ "index": 0, "embedding": [1.0] }] }),
            200,
        )
        .await;
        let a = crate::AiSettings::AzureOpenai {
            endpoint: url,
            deployment: "chat".into(),
            api_version: "2024-10-21".into(),
            api_key: Some("az".into()),
            embedding_deployment: Some("embed-3".into()),
            timeout_secs: 5,
        }
        .embedder()
        .unwrap()
        .unwrap();
        assert_eq!(a.name(), "azure-openai:embed-3");
        assert!(
            a.embed(vec!["a".into(), "b".into()], EmbedKind::Query)
                .await
                .is_err()
        );
        let (path, h, _) = seen.lock().unwrap()[0].clone();
        assert_eq!(
            path,
            "/openai/deployments/embed-3/embeddings?api-version=2024-10-21"
        );
        assert_eq!(h["api-key"], "az");
        // No embedding model, or Anthropic: words only.
        assert!(crate::AiSettings::Disabled.embedder().unwrap().is_none());
    }

    #[test]
    fn vertex_names_cannot_change_the_url() {
        let v = |project: &str, location: &str, model: &str| crate::provider::VertexSettings {
            project: project.into(),
            location: location.into(),
            model: model.into(),
            endpoint: None,
        };
        let mk = |s| {
            Vertex::with_auth(
                reqwest::Client::new(),
                &s,
                VertexAuth::Static(String::new()),
            )
        };
        assert!(
            mk(v("p", "global", "gemini-2.5-pro"))
                .unwrap()
                .url
                .starts_with("https://aiplatform.googleapis.com/v1/projects/p/locations/global/")
        );
        assert!(
            mk(v("p", "us-east5", "m"))
                .unwrap()
                .url
                .starts_with("https://us-east5-aiplatform.googleapis.com/")
        );
        for bad in [
            v("p/x", "l", "m"),
            v("p", "l.evil.com/x", "m"),
            v("p", "l", "m:streamGenerateContent?alt=sse"),
            v("", "l", "m"),
        ] {
            assert!(mk(bad).is_err());
        }
    }
}
