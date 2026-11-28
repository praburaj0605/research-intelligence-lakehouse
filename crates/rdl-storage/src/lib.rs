//! Tenant-scoped object storage (STO-1).
//!
//! * Callers never build paths. An [`ObjectKey`] is derived from a verified
//!   `TenantScope` + project + [`Zone`] + validated name, giving
//!   `tenants/{tenant}/projects/{project}/{zone}/{name}` (doc 02 §5, doc 04 §2
//!   "tenant prefixes").
//! * `raw/` and `quarantine/` are immutable: single puts use conditional
//!   create (`If-None-Match: *`); multipart uploads go to keys that contain a
//!   server-generated id, so they cannot collide with an existing object.
//! * SHA-256 and size are computed while writing; streaming writes enforce a
//!   size limit.
//!
//! Backends: S3-compatible (RustFS, AWS S3), Azure Blob Storage / ADLS Gen2,
//! Google Cloud Storage (EN-3.1, EN-3.2, TD-053), local filesystem, memory.
//! Without static keys the cloud backends use the platform's identity
//! (EKS IRSA, Azure workload/managed identity, GKE workload identity).

use bytes::Bytes;
use futures::{Stream, StreamExt, TryStreamExt};
use object_store::aws::{AmazonS3Builder, S3ConditionalPut};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, WriteMultipart};
use rdl_core::{ProjectId, TenantScope};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("invalid object name: {0}")]
    InvalidName(String),
    #[error("object not found")]
    NotFound,
    #[error("object already exists")]
    AlreadyExists,
    #[error("object exceeds the size limit of {limit} bytes")]
    TooLarge { limit: u64 },
    #[error("storage error: {0}")]
    Backend(#[source] object_store::Error),
    #[error("upload stream error: {0}")]
    Stream(String),
}

impl From<object_store::Error> for StorageError {
    fn from(e: object_store::Error) -> Self {
        match e {
            object_store::Error::NotFound { .. } => StorageError::NotFound,
            object_store::Error::AlreadyExists { .. }
            | object_store::Error::Precondition { .. } => StorageError::AlreadyExists,
            other => StorageError::Backend(other),
        }
    }
}

pub type StorageResult<T> = Result<T, StorageError>;

/// Data zones (doc 02 §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Zone {
    /// Temporary upload parts (mutable so a failed part can be re-sent).
    Staging,
    /// Uploads awaiting validation. Immutable.
    Quarantine,
    /// Validated original files. Immutable.
    Raw,
    Bronze,
    Silver,
    Gold,
    Features,
    Documents,
    Artifacts,
}

impl Zone {
    pub fn as_str(self) -> &'static str {
        match self {
            Zone::Staging => "staging",
            Zone::Quarantine => "quarantine",
            Zone::Raw => "raw",
            Zone::Bronze => "bronze",
            Zone::Silver => "silver",
            Zone::Gold => "gold",
            Zone::Features => "features",
            Zone::Documents => "documents",
            Zone::Artifacts => "artifacts",
        }
    }

    pub fn is_immutable(self) -> bool {
        matches!(self, Zone::Quarantine | Zone::Raw)
    }
}

/// A validated, tenant-scoped object location.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ObjectKey {
    zone: Zone,
    path: Path,
}

const MAX_SEGMENTS: usize = 8;
const MAX_SEGMENT_LEN: usize = 200;

fn valid_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_SEGMENT_LEN
        && s != "."
        && s != ".."
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'='))
}

impl ObjectKey {
    /// `name` is one or more `/`-separated segments of `[A-Za-z0-9._=-]`
    /// (no empty, `.`/`..` or hidden segments). User-supplied file names must
    /// be sanitised with [`sanitize_file_name`] first.
    pub fn new(
        scope: &TenantScope,
        project: ProjectId,
        zone: Zone,
        name: &str,
    ) -> StorageResult<Self> {
        let segs: Vec<&str> = name.split('/').collect();
        if segs.len() > MAX_SEGMENTS || !segs.iter().all(|s| valid_segment(s)) {
            return Err(StorageError::InvalidName(name.chars().take(80).collect()));
        }
        let path = Path::from(format!(
            "tenants/{}/projects/{}/{}/{}",
            scope.tenant_id,
            project.as_uuid(),
            zone.as_str(),
            name
        ));
        Ok(Self { zone, path })
    }

    /// Key for system maintenance tasks that act on a tenant's data without a
    /// user session (e.g. deleting abandoned upload parts). Same layout and
    /// validation as [`ObjectKey::new`]; use only from trusted worker code
    /// with a tenant id read from the database.
    pub fn for_maintenance(
        tenant: rdl_core::TenantId,
        project: ProjectId,
        zone: Zone,
        name: &str,
    ) -> StorageResult<Self> {
        let scope = TenantScope {
            tenant_id: tenant,
            actor: rdl_core::UserId(uuid::Uuid::nil()),
            role: rdl_core::Role::ReadOnly,
        };
        Self::new(&scope, project, zone, name)
    }

    pub fn zone(&self) -> Zone {
        self.zone
    }

    pub fn as_str(&self) -> &str {
        self.path.as_ref()
    }

    fn prefix(scope: &TenantScope, project: ProjectId, zone: Zone) -> Path {
        Path::from(format!(
            "tenants/{}/projects/{}/{}",
            scope.tenant_id,
            project.as_uuid(),
            zone.as_str()
        ))
    }
}

impl fmt::Debug for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjectKey({})", self.path)
    }
}

/// Turn an arbitrary user file name into a safe single segment, keeping the
/// extension where possible (e.g. `Survey Results (2026).CSV` -> `Survey_Results_2026_.CSV`).
pub fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let out = out.trim_start_matches(['.', '_']).to_string();
    let out: String = out.chars().take(MAX_SEGMENT_LEN).collect();
    if out.is_empty() {
        "file".to_string()
    } else {
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredObject {
    pub key: String,
    pub size: u64,
    /// Lower-case hex SHA-256 of the content.
    pub sha256: String,
    pub e_tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub key: String,
    pub size: u64,
    pub e_tag: Option<String>,
}

/// Settings for an S3-compatible backend such as RustFS.
#[derive(Clone)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    /// Static keys; both `None` = the platform identity (e.g. EKS IRSA).
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    /// Plain HTTP; only for local development and CI.
    pub allow_http: bool,
}

/// Azure Blob Storage or ADLS Gen2 (hierarchical namespace) container.
#[derive(Clone)]
pub struct AzureConfig {
    pub account: String,
    pub container: String,
    /// Account key; `None` = workload or managed identity.
    pub access_key: Option<String>,
}

impl fmt::Debug for AzureConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AzureConfig")
            .field("account", &self.account)
            .field("container", &self.container)
            .field(
                "access_key",
                &self.access_key.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// Google Cloud Storage bucket.
#[derive(Clone)]
pub struct GcsConfig {
    pub bucket: String,
    /// Service account key JSON; `None` = workload identity / default credentials.
    pub service_account_key: Option<String>,
}

impl fmt::Debug for GcsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GcsConfig")
            .field("bucket", &self.bucket)
            .field(
                "service_account_key",
                &self.service_account_key.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl fmt::Debug for S3Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .field("allow_http", &self.allow_http)
            .finish()
    }
}

/// Multipart part size; S3 requires ≥ 5 MiB for all parts except the last.
pub const PART_SIZE: usize = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct Storage {
    store: Arc<dyn ObjectStore>,
}

impl Storage {
    pub fn memory() -> Self {
        Self {
            store: Arc::new(object_store::memory::InMemory::new()),
        }
    }

    pub fn local(root: &std::path::Path) -> StorageResult<Self> {
        std::fs::create_dir_all(root).map_err(|e| StorageError::Stream(e.to_string()))?;
        let fs = object_store::local::LocalFileSystem::new_with_prefix(root)?;
        Ok(Self {
            store: Arc::new(fs),
        })
    }

    pub fn s3(c: &S3Config) -> StorageResult<Self> {
        // `from_env` supplies the platform identity (web identity token, ECS or
        // instance metadata) when no keys are configured.
        let mut b = if c.access_key.is_some() {
            AmazonS3Builder::new()
        } else {
            AmazonS3Builder::from_env()
        };
        if let (Some(k), Some(s)) = (&c.access_key, &c.secret_key) {
            b = b.with_access_key_id(k).with_secret_access_key(s);
        }
        let s3 = b
            .with_endpoint(&c.endpoint)
            .with_region(&c.region)
            .with_bucket_name(&c.bucket)
            .with_allow_http(c.allow_http)
            // RustFS and most self-hosted S3 servers use path-style URLs.
            .with_virtual_hosted_style_request(false)
            // Conditional create (If-None-Match) for immutable zones.
            .with_conditional_put(S3ConditionalPut::ETagMatch)
            .build()?;
        Ok(Self {
            store: Arc::new(s3),
        })
    }

    /// Azure Blob Storage / ADLS Gen2. Immutable zones use `If-None-Match: *`.
    pub fn azure(c: &AzureConfig) -> StorageResult<Self> {
        let mut b = if c.access_key.is_some() {
            object_store::azure::MicrosoftAzureBuilder::new()
        } else {
            object_store::azure::MicrosoftAzureBuilder::from_env()
        };
        b = b.with_account(&c.account).with_container_name(&c.container);
        if let Some(k) = &c.access_key {
            b = b.with_access_key(k);
        }
        Ok(Self {
            store: Arc::new(b.build()?),
        })
    }

    /// Google Cloud Storage. Immutable zones use `ifGenerationMatch=0`.
    pub fn gcs(c: &GcsConfig) -> StorageResult<Self> {
        let mut b = if c.service_account_key.is_some() {
            object_store::gcp::GoogleCloudStorageBuilder::new()
        } else {
            object_store::gcp::GoogleCloudStorageBuilder::from_env()
        };
        b = b.with_bucket_name(&c.bucket);
        if let Some(k) = &c.service_account_key {
            b = b.with_service_account_key(k);
        }
        Ok(Self {
            store: Arc::new(b.build()?),
        })
    }

    /// Write a whole object. Immutable zones refuse to overwrite.
    pub async fn put(&self, key: &ObjectKey, data: Bytes) -> StorageResult<StoredObject> {
        let sha256 = hex::encode(Sha256::digest(&data));
        let size = data.len() as u64;
        let mode = if key.zone.is_immutable() {
            PutMode::Create
        } else {
            PutMode::Overwrite
        };
        let r = self
            .store
            .put_opts(
                &key.path,
                PutPayload::from_bytes(data),
                PutOptions {
                    mode,
                    ..Default::default()
                },
            )
            .await?;
        Ok(StoredObject {
            key: key.as_str().to_string(),
            size,
            sha256,
            e_tag: r.e_tag,
        })
    }

    /// Stream an object of unknown size through a multipart upload, hashing
    /// as it goes and aborting if `limit` bytes are exceeded. For immutable
    /// zones the key must not exist yet (checked first; keys there are built
    /// from server-generated ids, so a race cannot produce a collision).
    pub async fn put_stream<S, E>(
        &self,
        key: &ObjectKey,
        mut stream: S,
        limit: u64,
    ) -> StorageResult<StoredObject>
    where
        S: Stream<Item = Result<Bytes, E>> + Unpin,
        E: fmt::Display,
    {
        if key.zone.is_immutable() && self.exists(key).await? {
            return Err(StorageError::AlreadyExists);
        }
        let upload = self.store.put_multipart(&key.path).await?;
        let mut w = WriteMultipart::new_with_chunk_size(upload, PART_SIZE);
        let mut hasher = Sha256::new();
        let mut size: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    let _ = w.abort().await;
                    return Err(StorageError::Stream(e.to_string()));
                }
            };
            size += chunk.len() as u64;
            if size > limit {
                let _ = w.abort().await;
                return Err(StorageError::TooLarge { limit });
            }
            hasher.update(&chunk);
            w.wait_for_capacity(4).await?;
            w.write(&chunk);
        }
        let r = w.finish().await?;
        Ok(StoredObject {
            key: key.as_str().to_string(),
            size,
            sha256: hex::encode(hasher.finalize()),
            e_tag: r.e_tag,
        })
    }

    pub async fn get(&self, key: &ObjectKey) -> StorageResult<Bytes> {
        Ok(self.store.get(&key.path).await?.bytes().await?)
    }

    /// Stream an object in chunks (for large files).
    /// Store a local file, streamed in chunks.
    pub async fn put_file(
        &self,
        key: &ObjectKey,
        path: &std::path::Path,
    ) -> StorageResult<StoredObject> {
        use tokio::io::AsyncReadExt;
        let f = tokio::fs::File::open(path)
            .await
            .map_err(|e| StorageError::Stream(e.to_string()))?;
        let chunks = futures::stream::unfold(Some(f), |state| async move {
            let mut f = state?;
            let mut buf = Vec::with_capacity(8 << 20);
            match (&mut f).take(8 << 20).read_to_end(&mut buf).await {
                Ok(0) => None,
                Ok(_) => Some((Ok::<_, std::io::Error>(Bytes::from(buf)), Some(f))),
                Err(e) => Some((Err(e), None)),
            }
        });
        self.put_stream(key, Box::pin(chunks), u64::MAX).await
    }

    pub async fn get_stream(
        &self,
        key: &ObjectKey,
    ) -> StorageResult<impl Stream<Item = StorageResult<Bytes>> + use<>> {
        let r = self.store.get(&key.path).await?;
        Ok(r.into_stream().map_err(StorageError::from))
    }

    pub async fn get_range(
        &self,
        key: &ObjectKey,
        range: std::ops::Range<u64>,
    ) -> StorageResult<Bytes> {
        Ok(self.store.get_range(&key.path, range).await?)
    }

    pub async fn head(&self, key: &ObjectKey) -> StorageResult<ObjectInfo> {
        let m = self.store.head(&key.path).await?;
        Ok(ObjectInfo {
            key: m.location.to_string(),
            size: m.size,
            e_tag: m.e_tag,
        })
    }

    pub async fn exists(&self, key: &ObjectKey) -> StorageResult<bool> {
        match self.store.head(&key.path).await {
            Ok(_) => Ok(true),
            Err(object_store::Error::NotFound { .. }) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn delete(&self, key: &ObjectKey) -> StorageResult<()> {
        match self.store.delete(&key.path).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Delete every object of one project in every zone (US-10.3). Returns
    /// the number deleted. Immutability (create-only writes) does not prevent
    /// deletion; this is the retention/erasure path.
    pub async fn delete_project(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> StorageResult<usize> {
        let mut n = 0;
        for zone in [
            Zone::Staging,
            Zone::Quarantine,
            Zone::Raw,
            Zone::Bronze,
            Zone::Silver,
            Zone::Gold,
            Zone::Features,
            Zone::Documents,
            Zone::Artifacts,
        ] {
            let prefix = ObjectKey::prefix(scope, project, zone);
            let paths: Vec<Path> = self
                .store
                .list(Some(&prefix))
                .map_ok(|m| m.location)
                .try_collect()
                .await?;
            for p in paths {
                match self.store.delete(&p).await {
                    Ok(()) | Err(object_store::Error::NotFound { .. }) => n += 1,
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Ok(n)
    }

    /// List objects in one zone of one project of the caller's tenant.
    pub async fn list(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        zone: Zone,
    ) -> StorageResult<Vec<ObjectInfo>> {
        let prefix = ObjectKey::prefix(scope, project, zone);
        let mut out: Vec<ObjectInfo> = self
            .store
            .list(Some(&prefix))
            .map_ok(|m| ObjectInfo {
                key: m.location.to_string(),
                size: m.size,
                e_tag: m.e_tag,
            })
            .try_collect()
            .await?;
        out.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rdl_core::{Role, TenantId, UserId};

    fn scope() -> TenantScope {
        TenantScope {
            tenant_id: TenantId::new(),
            actor: UserId::new(),
            role: Role::Researcher,
        }
    }

    #[test]
    fn keys_are_tenant_and_project_prefixed() {
        let s = scope();
        let p = ProjectId::new();
        let k = ObjectKey::new(&s, p, Zone::Raw, "u1/data.csv").unwrap();
        assert_eq!(
            k.as_str(),
            format!(
                "tenants/{}/projects/{}/raw/u1/data.csv",
                s.tenant_id,
                p.as_uuid()
            )
        );
    }

    #[test]
    fn traversal_and_odd_names_are_rejected() {
        let s = scope();
        let p = ProjectId::new();
        for bad in [
            "",
            "..",
            "../x",
            "a/../b",
            "a//b",
            "/abs",
            ".hidden",
            "a b",
            "x\\y",
            "ü.csv",
            "a/b/c/d/e/f/g/h/i",
        ] {
            assert!(
                ObjectKey::new(&s, p, Zone::Raw, bad).is_err(),
                "{bad:?} must be rejected"
            );
        }
        assert!(ObjectKey::new(&s, p, Zone::Raw, &"a".repeat(201)).is_err());
    }

    #[test]
    fn file_names_are_sanitised_to_one_safe_segment() {
        assert_eq!(
            sanitize_file_name("Survey Results (2026).CSV"),
            "Survey_Results_2026_.CSV"
        );
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Users\\me\\data.xlsx"), "data.xlsx");
        assert_eq!(sanitize_file_name(".env"), "env");
        assert_eq!(sanitize_file_name("..."), "file");
        assert_eq!(sanitize_file_name("données.json"), "donn_es.json");
        let s = scope();
        for n in [
            "Survey Results (2026).CSV",
            "../../etc/passwd",
            "...",
            "données.json",
        ] {
            ObjectKey::new(&s, ProjectId::new(), Zone::Raw, &sanitize_file_name(n)).unwrap();
        }
    }

    #[test]
    fn s3_config_debug_redacts_credentials() {
        let c = S3Config {
            endpoint: "http://x".into(),
            region: "us-east-1".into(),
            bucket: "b".into(),
            access_key: Some("AKIASECRET".into()),
            secret_key: Some("supersecret".into()),
            allow_http: true,
        };
        let d = format!("{c:?}");
        assert!(!d.contains("AKIASECRET") && !d.contains("supersecret"));
    }
}
