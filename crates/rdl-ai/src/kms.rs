//! Keys wrapped by a cloud key service (EN-3.5, TD-059). A deployment may
//! give the connector key wrapped instead of in the clear:
//!
//! - `kms:aws:<key ARN>:<base64 ciphertext>`: AWS KMS `Decrypt`, signed with
//!   the AWS credential chain (EKS IRSA, instance role);
//! - `kms:gcp:projects/…/cryptoKeys/<key>:<base64 ciphertext>`: Cloud KMS
//!   `decrypt` with the Google credential chain (GKE workload identity);
//! - `kms:azure:https://<vault>.vault.azure.net/keys/<name>/<version>:<base64url>`:
//!   Key Vault `unwrapkey` (RSA-OAEP-256) with Entra workload identity.
//!
//! The key is unwrapped once at start-up and kept only in memory. It lives
//! here because this crate already signs in to the three clouds.

use crate::cloud::{Entra, aws_credentials};
use crate::provider::{LlmError, http_error};
use base64::Engine as _;
use object_store::aws::AwsAuthorizer;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;
const B64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;
const KEY_VAULT_SCOPE: &str = "https://vault.azure.net/.default";

fn err(m: impl std::fmt::Display) -> LlmError {
    LlmError::Provider(format!("key service: {m}"))
}

/// Whether a configured secret is a wrapped key reference.
pub fn is_wrapped(value: &str) -> bool {
    value.starts_with("kms:")
}

/// A parsed `kms:` reference.
#[derive(Debug, PartialEq)]
pub enum Wrapped<'a> {
    Aws {
        region: &'a str,
        key: &'a str,
        ciphertext: Vec<u8>,
    },
    Gcp {
        key: &'a str,
        ciphertext: Vec<u8>,
    },
    Azure {
        key_url: &'a str,
        ciphertext: Vec<u8>,
    },
}

/// Check a `kms:` reference without contacting anything.
pub fn parse(value: &str) -> Result<Wrapped<'_>, LlmError> {
    let rest = value
        .strip_prefix("kms:")
        .ok_or_else(|| err("not a kms: reference"))?;
    let (service, rest) = rest
        .split_once(':')
        .ok_or_else(|| err("expected kms:<aws|gcp|azure>:<key>:<ciphertext>"))?;
    let (key, ct) = rest
        .rsplit_once(':')
        .ok_or_else(|| err("expected kms:<service>:<key>:<ciphertext>"))?;
    match service {
        "aws" => {
            // arn:aws:kms:<region>:<account>:key/<id> (or alias/…)
            let parts: Vec<&str> = key.split(':').collect();
            if parts.len() < 6 || parts[0] != "arn" || parts[2] != "kms" {
                return Err(err("an AWS key must be given as its ARN"));
            }
            Ok(Wrapped::Aws {
                region: parts[3],
                key,
                ciphertext: B64
                    .decode(ct)
                    .map_err(|_| err("the ciphertext is not base64"))?,
            })
        }
        "gcp" => {
            let ok = key.starts_with("projects/")
                && key.contains("/cryptoKeys/")
                && key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
            if !ok {
                return Err(err(
                    "a Google key must be projects/…/locations/…/keyRings/…/cryptoKeys/…",
                ));
            }
            Ok(Wrapped::Gcp {
                key,
                ciphertext: B64
                    .decode(ct)
                    .map_err(|_| err("the ciphertext is not base64"))?,
            })
        }
        "azure" => {
            let ok = key.starts_with("https://")
                && key.contains(".vault.azure.net/keys/")
                && !key.contains('?')
                && !key.contains('#');
            if !ok {
                return Err(err(
                    "an Azure key must be https://<vault>.vault.azure.net/keys/<name>/<version>",
                ));
            }
            Ok(Wrapped::Azure {
                key_url: key,
                ciphertext: B64URL
                    .decode(ct.trim_end_matches('='))
                    .map_err(|_| err("the ciphertext is not base64url"))?,
            })
        }
        other => Err(err(format!(
            "unknown key service {other} (aws, gcp or azure)"
        ))),
    }
}

/// Unwrap a `kms:` reference with the platform's own identity.
pub async fn unwrap(value: &str) -> Result<Vec<u8>, LlmError> {
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(err)?;
    match parse(value)? {
        Wrapped::Aws {
            region,
            key,
            ciphertext,
        } => {
            let provider = aws_credentials(region)?;
            let cred = provider
                .get_credential()
                .await
                .map_err(|e| err(format!("AWS credentials: {e}")))?;
            aws_decrypt(
                &http,
                &format!("https://kms.{region}.amazonaws.com/"),
                region,
                key,
                &ciphertext,
                &cred,
            )
            .await
        }
        Wrapped::Gcp { key, ciphertext } => {
            let gcs = object_store::gcp::GoogleCloudStorageBuilder::from_env()
                .with_bucket_name("rdl-credentials-only")
                .build()
                .map_err(|e| err(format!("Google credentials: {e}")))?;
            let token = gcs
                .credentials()
                .get_credential()
                .await
                .map_err(|e| err(format!("Google credentials: {e}")))?;
            gcp_decrypt(
                &http,
                "https://cloudkms.googleapis.com",
                key,
                &ciphertext,
                &token.bearer,
            )
            .await
        }
        Wrapped::Azure {
            key_url,
            ciphertext,
        } => {
            let entra = Entra::from_env_for(http.clone(), KEY_VAULT_SCOPE)?;
            azure_unwrap(&http, key_url, &ciphertext, &entra.token().await?).await
        }
    }
}

pub(crate) async fn aws_decrypt(
    http: &reqwest::Client,
    endpoint: &str,
    region: &str,
    key: &str,
    ciphertext: &[u8],
    cred: &object_store::aws::AwsCredential,
) -> Result<Vec<u8>, LlmError> {
    let body = serde_json::to_vec(
        &serde_json::json!({ "KeyId": key, "CiphertextBlob": B64.encode(ciphertext) }),
    )
    .map_err(err)?;
    let mut signed = http::Request::builder()
        .method("POST")
        .uri(endpoint)
        .header("content-type", "application/x-amz-json-1.1")
        .header("x-amz-target", "TrentService.Decrypt")
        .body(object_store::client::HttpRequestBody::from(body.clone()))
        .map_err(err)?;
    AwsAuthorizer::new(cred, "kms", region)
        .try_authorize(&mut signed, None)
        .map_err(|e| err(format!("signing: {e}")))?;
    let mut r = http.post(endpoint);
    for (k, v) in signed.headers() {
        r = r.header(k, v);
    }
    let v = answer(r.body(body).send().await.map_err(http_error)?).await?;
    B64.decode(
        v["Plaintext"]
            .as_str()
            .ok_or_else(|| err("no Plaintext in the answer"))?,
    )
    .map_err(err)
}

pub(crate) async fn gcp_decrypt(
    http: &reqwest::Client,
    base: &str,
    key: &str,
    ciphertext: &[u8],
    bearer: &str,
) -> Result<Vec<u8>, LlmError> {
    let res = http
        .post(format!("{}/v1/{key}:decrypt", base.trim_end_matches('/')))
        .bearer_auth(bearer)
        .json(&serde_json::json!({ "ciphertext": B64.encode(ciphertext) }))
        .send()
        .await
        .map_err(http_error)?;
    let v = answer(res).await?;
    B64.decode(
        v["plaintext"]
            .as_str()
            .ok_or_else(|| err("no plaintext in the answer"))?,
    )
    .map_err(err)
}

pub(crate) async fn azure_unwrap(
    http: &reqwest::Client,
    key_url: &str,
    ciphertext: &[u8],
    bearer: &str,
) -> Result<Vec<u8>, LlmError> {
    let res = http
        .post(format!(
            "{}/unwrapkey?api-version=7.4",
            key_url.trim_end_matches('/')
        ))
        .bearer_auth(bearer)
        .json(&serde_json::json!({ "alg": "RSA-OAEP-256", "value": B64URL.encode(ciphertext) }))
        .send()
        .await
        .map_err(http_error)?;
    let v = answer(res).await?;
    B64URL
        .decode(
            v["value"]
                .as_str()
                .ok_or_else(|| err("no value in the answer"))?
                .trim_end_matches('='),
        )
        .map_err(err)
}

async fn answer(res: reqwest::Response) -> Result<serde_json::Value, LlmError> {
    let status = res.status();
    let v: serde_json::Value = res.json().await.map_err(http_error)?;
    if !status.is_success() {
        let msg = v["message"]
            .as_str()
            .or(v["error"]["message"].as_str())
            .or(v["__type"].as_str())
            .unwrap_or("request failed");
        return Err(err(format!("{status}: {msg}")));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use axum::body::Bytes;
    use axum::http::HeaderMap;
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

    async fn server(reply: serde_json::Value) -> (String, Seen) {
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
                let h = req.headers().clone();
                let b = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                seen.lock().unwrap().push((pq, h, b));
                axum::Json(reply)
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, seen)
    }

    #[test]
    fn references_are_checked_before_anything_is_called() {
        let arn = "arn:aws:kms:eu-central-1:111122223333:key/1234abcd";
        assert_eq!(
            parse(&format!("kms:aws:{arn}:{}", B64.encode(b"ct"))).unwrap(),
            Wrapped::Aws {
                region: "eu-central-1",
                key: arn,
                ciphertext: b"ct".to_vec()
            }
        );
        let gk = "projects/p/locations/europe/keyRings/rdl/cryptoKeys/connector";
        assert!(
            matches!(parse(&format!("kms:gcp:{gk}:{}", B64.encode(b"x"))).unwrap(), Wrapped::Gcp { key, .. } if key == gk)
        );
        let ak = "https://uni.vault.azure.net/keys/connector/0123";
        assert!(
            matches!(parse(&format!("kms:azure:{ak}:{}", B64URL.encode(b"x"))).unwrap(), Wrapped::Azure { key_url, .. } if key_url == ak)
        );
        for bad in [
            "kms:aws:key/123:Y3Q=",
            "kms:aws:arn:aws:kms:r:a:key/1:not base64!",
            "kms:gcp:../other:Y3Q=",
            "kms:azure:http://uni.vault.azure.net/keys/k/1:eA",
            "kms:azure:https://evil.example.org/keys/k/1:eA",
            "kms:vault:x:Y3Q=",
            "kms:aws",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(is_wrapped("kms:aws:x") && !is_wrapped("c2VjcmV0"));
    }

    #[tokio::test]
    async fn aws_kms_decrypt_is_signed() {
        let (url, seen) =
            server(serde_json::json!({ "Plaintext": B64.encode([7u8; 32]), "KeyId": "k" })).await;
        let cred = object_store::aws::AwsCredential {
            key_id: "AKIDTEST".into(),
            secret_key: "s".into(),
            token: Some("tok".into()),
        };
        let out = aws_decrypt(
            &reqwest::Client::new(),
            &format!("{url}/"),
            "eu-central-1",
            "arn:aws:kms:eu-central-1:1:key/k",
            b"wrapped",
            &cred,
        )
        .await
        .unwrap();
        assert_eq!(out, vec![7u8; 32]);
        let (_, h, body) = seen.lock().unwrap()[0].clone();
        assert_eq!(h["x-amz-target"], "TrentService.Decrypt");
        assert!(
            h["authorization"]
                .to_str()
                .unwrap()
                .contains("/eu-central-1/kms/aws4_request")
        );
        assert_eq!(h["x-amz-security-token"], "tok");
        let b: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(b["CiphertextBlob"], B64.encode(b"wrapped"));
    }

    #[tokio::test]
    async fn gcp_and_azure_unwrap() {
        let (url, seen) = server(serde_json::json!({ "plaintext": B64.encode([1u8; 32]) })).await;
        let key = "projects/p/locations/l/keyRings/r/cryptoKeys/k";
        assert_eq!(
            gcp_decrypt(&reqwest::Client::new(), &url, key, b"c", "g-tok")
                .await
                .unwrap(),
            vec![1u8; 32]
        );
        let (path, h, _) = seen.lock().unwrap()[0].clone();
        assert_eq!(path, format!("/v1/{key}:decrypt"));
        assert_eq!(h["authorization"], "Bearer g-tok");

        let (url, seen) =
            server(serde_json::json!({ "kid": "k", "value": B64URL.encode([2u8; 32]) })).await;
        assert_eq!(
            azure_unwrap(
                &reqwest::Client::new(),
                &format!("{url}/keys/connector/0123"),
                b"c",
                "az-tok"
            )
            .await
            .unwrap(),
            vec![2u8; 32]
        );
        let (path, _, body) = seen.lock().unwrap()[0].clone();
        assert_eq!(path, "/keys/connector/0123/unwrapkey?api-version=7.4");
        let b: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(b["alg"], "RSA-OAEP-256");
    }
}
