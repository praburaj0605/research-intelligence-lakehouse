//! Malware scanning (KI-016; doc 02 §6 step 4). Uploads are scanned *before*
//! anything leaves quarantine and the step fails closed: an infected file is
//! rejected, and a scanner error retries the job, so nothing is promoted
//! unscanned.
//!
//! `ClamdScanner` speaks clamd's INSTREAM protocol over TCP: `zINSTREAM\0`,
//! then chunks of `<u32 big-endian length><bytes>`, then a zero length.
//! Replies are `stream: OK` or `stream: <signature> FOUND`.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    Infected { signature: String },
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("malware scanner unavailable: {0}")]
    Unavailable(String),
    #[error("malware scanner error: {0}")]
    Scanner(String),
}

pub type ScanFuture<'a> = Pin<Box<dyn Future<Output = Result<Verdict, ScanError>> + Send + 'a>>;

pub trait Scanner: Send + Sync {
    fn scan<'a>(&'a self, path: &'a Path) -> ScanFuture<'a>;
    /// Short name recorded in manifests ("clamd", "disabled").
    fn name(&self) -> &'static str;
}

/// No scanning. Only allowed when `RDL_ENV` is dev or test (enforced in config).
pub struct DisabledScanner;

impl Scanner for DisabledScanner {
    fn scan<'a>(&'a self, _path: &'a Path) -> ScanFuture<'a> {
        Box::pin(async { Ok(Verdict::Clean) })
    }
    fn name(&self) -> &'static str {
        "disabled"
    }
}

pub struct ClamdScanner {
    addr: String,
    timeout: Duration,
}

const CHUNK: usize = 1024 * 1024;

impl ClamdScanner {
    pub fn new(addr: impl Into<String>, timeout: Duration) -> Self {
        Self {
            addr: addr.into(),
            timeout,
        }
    }

    async fn scan_inner(&self, path: &Path) -> Result<Verdict, ScanError> {
        let mut sock = tokio::net::TcpStream::connect(&self.addr)
            .await
            .map_err(|e| ScanError::Unavailable(e.to_string()))?;
        sock.write_all(b"zINSTREAM\0")
            .await
            .map_err(|e| ScanError::Unavailable(e.to_string()))?;
        let mut f = tokio::fs::File::open(path)
            .await
            .map_err(|e| ScanError::Scanner(e.to_string()))?;
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = f
                .read(&mut buf)
                .await
                .map_err(|e| ScanError::Scanner(e.to_string()))?;
            if n == 0 {
                break;
            }
            sock.write_all(&(n as u32).to_be_bytes())
                .await
                .map_err(|e| ScanError::Unavailable(e.to_string()))?;
            sock.write_all(&buf[..n])
                .await
                .map_err(|e| ScanError::Unavailable(e.to_string()))?;
        }
        sock.write_all(&0u32.to_be_bytes())
            .await
            .map_err(|e| ScanError::Unavailable(e.to_string()))?;
        let mut reply = Vec::new();
        sock.read_to_end(&mut reply)
            .await
            .map_err(|e| ScanError::Unavailable(e.to_string()))?;
        parse_reply(&reply)
    }
}

/// Parse a clamd INSTREAM reply. Anything unexpected is an error (fail closed).
pub fn parse_reply(reply: &[u8]) -> Result<Verdict, ScanError> {
    let text = String::from_utf8_lossy(reply);
    let text = text.trim_end_matches(['\0', '\n', '\r']).trim();
    let body = text.strip_prefix("stream:").map(str::trim).unwrap_or(text);
    if body == "OK" {
        return Ok(Verdict::Clean);
    }
    if let Some(sig) = body.strip_suffix(" FOUND") {
        let signature: String = sig
            .trim()
            .chars()
            .filter(|c| c.is_ascii_graphic() || *c == ' ')
            .take(200)
            .collect();
        return Ok(Verdict::Infected { signature });
    }
    Err(ScanError::Scanner(body.chars().take(200).collect()))
}

impl Scanner for ClamdScanner {
    fn scan<'a>(&'a self, path: &'a Path) -> ScanFuture<'a> {
        Box::pin(async move {
            match tokio::time::timeout(self.timeout, self.scan_inner(path)).await {
                Ok(r) => r,
                Err(_) => Err(ScanError::Unavailable("timed out".into())),
            }
        })
    }
    fn name(&self) -> &'static str {
        "clamd"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_clamd_replies_and_fails_closed() {
        assert_eq!(parse_reply(b"stream: OK\0").unwrap(), Verdict::Clean);
        assert_eq!(
            parse_reply(b"stream: Win.Test.EICAR_HDB-1 FOUND\0").unwrap(),
            Verdict::Infected {
                signature: "Win.Test.EICAR_HDB-1".into()
            }
        );
        assert!(parse_reply(b"INSTREAM size limit exceeded. ERROR\0").is_err());
        assert!(parse_reply(b"").is_err());
        assert!(parse_reply(b"garbage").is_err());
    }
}
