//! DG-6: storage behaviour the platform relies on, run identically against
//! every backend. The S3 run targets RustFS in CI (`RDL_TEST_S3_ENDPOINT`);
//! with `RDL_REQUIRE_S3=1` a missing endpoint is a failure, not a skip.

#![allow(clippy::unwrap_used)]

use bytes::Bytes;
use futures::stream;
use rdl_core::{ProjectId, Role, TenantId, TenantScope, UserId};
use rdl_storage::{ObjectKey, S3Config, Storage, StorageError, Zone};
use sha2::{Digest, Sha256};

fn scope() -> TenantScope {
    TenantScope {
        tenant_id: TenantId::new(),
        actor: UserId::new(),
        role: Role::Researcher,
    }
}

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// Deterministic pseudo-random bytes (incompressible, no extra deps).
fn data(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x & 0xff) as u8
        })
        .collect()
}

async fn suite(st: Storage) {
    let a = scope();
    let b = scope();
    let p = ProjectId::new();

    // 1. Round trip with checksum.
    let k = ObjectKey::new(&a, p, Zone::Raw, "u1/hello.txt").unwrap();
    let w = st.put(&k, Bytes::from_static(b"hello")).await.unwrap();
    assert_eq!(
        w.sha256,
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    assert_eq!(w.size, 5);
    assert_eq!(st.get(&k).await.unwrap(), Bytes::from_static(b"hello"));
    assert_eq!(st.head(&k).await.unwrap().size, 5);

    // 2. Immutable raw zone: no overwrite, content unchanged.
    let again = st.put(&k, Bytes::from_static(b"tampered")).await;
    assert!(
        matches!(again, Err(StorageError::AlreadyExists)),
        "{again:?}"
    );
    assert_eq!(st.get(&k).await.unwrap(), Bytes::from_static(b"hello"));
    // Mutable zones may overwrite.
    let s = ObjectKey::new(&a, p, Zone::Silver, "t/part-0.parquet").unwrap();
    st.put(&s, Bytes::from_static(b"v1")).await.unwrap();
    st.put(&s, Bytes::from_static(b"v2")).await.unwrap();
    assert_eq!(st.get(&s).await.unwrap(), Bytes::from_static(b"v2"));

    // 3. Multipart streaming (> 1 part), hashed while streaming.
    let big = data(19 * 1024 * 1024 + 123, 7);
    let chunks: Vec<Result<Bytes, std::io::Error>> = big
        .chunks(1024 * 1024 + 17)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect();
    let mk = ObjectKey::new(&a, p, Zone::Raw, "u2/big.bin").unwrap();
    let w = st
        .put_stream(&mk, stream::iter(chunks), 64 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(w.size, big.len() as u64);
    assert_eq!(w.sha256, sha(&big));
    assert_eq!(sha(&st.get(&mk).await.unwrap()), sha(&big));
    // Range read from the middle of a multipart object.
    let r = st.get_range(&mk, 9_000_000..9_000_100).await.unwrap();
    assert_eq!(&r[..], &big[9_000_000..9_000_100]);
    // Streaming into an existing immutable key is refused.
    let one: Vec<Result<Bytes, std::io::Error>> = vec![Ok(Bytes::from_static(b"x"))];
    assert!(matches!(
        st.put_stream(&mk, stream::iter(one), 10).await,
        Err(StorageError::AlreadyExists)
    ));

    // 4. Size limit enforced mid-stream; nothing is left behind.
    let lk = ObjectKey::new(&a, p, Zone::Quarantine, "u3/too-big.bin").unwrap();
    let chunks: Vec<Result<Bytes, std::io::Error>> = (0..10)
        .map(|i| Ok(Bytes::from(data(1024 * 1024, i))))
        .collect();
    let r = st
        .put_stream(&lk, stream::iter(chunks), 3 * 1024 * 1024)
        .await;
    assert!(matches!(r, Err(StorageError::TooLarge { .. })), "{r:?}");
    assert!(!st.exists(&lk).await.unwrap());

    // 5. Client stream failure aborts the upload.
    let ek = ObjectKey::new(&a, p, Zone::Quarantine, "u4/broken.bin").unwrap();
    let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
        Ok(Bytes::from(data(1024, 1))),
        Err(std::io::Error::other("client disconnected")),
    ];
    assert!(matches!(
        st.put_stream(&ek, stream::iter(chunks), 1 << 20).await,
        Err(StorageError::Stream(_))
    ));
    assert!(!st.exists(&ek).await.unwrap());

    // 6. Listing is confined to tenant + project + zone.
    let kb = ObjectKey::new(&b, p, Zone::Raw, "u1/hello.txt").unwrap();
    st.put(&kb, Bytes::from_static(b"other tenant"))
        .await
        .unwrap();
    let la = st.list(&a, p, Zone::Raw).await.unwrap();
    assert_eq!(la.len(), 2, "{la:?}");
    assert!(
        la.iter()
            .all(|o| o.key.starts_with(&format!("tenants/{}/", a.tenant_id)))
    );
    assert_eq!(st.list(&b, p, Zone::Raw).await.unwrap().len(), 1);
    assert!(st.list(&a, p, Zone::Gold).await.unwrap().is_empty());

    // 7. Not-found semantics; delete is idempotent.
    let missing = ObjectKey::new(&a, p, Zone::Bronze, "nope.parquet").unwrap();
    assert!(matches!(
        st.get(&missing).await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        st.head(&missing).await,
        Err(StorageError::NotFound)
    ));
    st.delete(&s).await.unwrap();
    st.delete(&s).await.unwrap();
    assert!(matches!(st.get(&s).await, Err(StorageError::NotFound)));
}

#[tokio::test]
async fn in_memory_backend() {
    suite(Storage::memory()).await;
}

#[tokio::test]
async fn local_filesystem_backend() {
    let dir = tempfile::tempdir().unwrap();
    suite(Storage::local(dir.path()).unwrap()).await;
}

#[tokio::test]
async fn s3_backend_rustfs() {
    let Ok(endpoint) = std::env::var("RDL_TEST_S3_ENDPOINT") else {
        assert!(
            std::env::var("RDL_REQUIRE_S3").is_err(),
            "RDL_REQUIRE_S3 set but RDL_TEST_S3_ENDPOINT missing"
        );
        eprintln!("skipping S3 suite: RDL_TEST_S3_ENDPOINT not set (runs in CI against RustFS)");
        return;
    };
    let cfg = S3Config {
        endpoint,
        region: std::env::var("RDL_TEST_S3_REGION").unwrap_or_else(|_| "us-east-1".into()),
        bucket: std::env::var("RDL_TEST_S3_BUCKET").unwrap_or_else(|_| "rdl-test".into()),
        access_key: Some(std::env::var("RDL_TEST_S3_ACCESS_KEY").unwrap()),
        secret_key: Some(std::env::var("RDL_TEST_S3_SECRET_KEY").unwrap()),
        allow_http: true,
    };
    suite(Storage::s3(&cfg).unwrap()).await;
}
