//! Encryption of connection passwords at rest (TD-051): AES-256-GCM with a
//! deployment key (`RDL_CONNECTORS__SECRET_KEY`, 32 bytes, base64; usually a
//! file secret). The tenant and connection ids are bound in as associated
//! data, so a ciphertext copied to another row or tenant does not decrypt.

use aes_gcm::aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine;
use uuid::Uuid;

#[derive(Clone)]
pub struct SecretBox(Aes256Gcm);

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretBox(..)")
    }
}

impl SecretBox {
    /// From a base64 key of exactly 32 bytes.
    pub fn from_base64(key: &str) -> Result<Self, String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(key.trim())
            .map_err(|_| "the connector secret key is not base64".to_string())?;
        if bytes.len() != 32 {
            return Err(
                "the connector secret key must be 32 bytes (base64 of 32 random bytes)".into(),
            );
        }
        let key: [u8; 32] = bytes.try_into().map_err(|_| "key length".to_string())?;
        Ok(Self(Aes256Gcm::new(&Key::<Aes256Gcm>::from(key))))
    }

    fn aad(tenant: Uuid, connection: Uuid) -> [u8; 32] {
        let mut a = [0u8; 32];
        a[..16].copy_from_slice(tenant.as_bytes());
        a[16..].copy_from_slice(connection.as_bytes());
        a
    }

    /// (ciphertext, nonce) for one connection's password.
    pub fn seal(&self, tenant: Uuid, connection: Uuid, secret: &str) -> (Vec<u8>, Vec<u8>) {
        let mut nonce = [0u8; 12];
        OsRng.fill_bytes(&mut nonce);
        let aad = Self::aad(tenant, connection);
        let ct = self
            .0
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: secret.as_bytes(),
                    aad: &aad,
                },
            )
            .expect("AES-GCM encryption cannot fail for small inputs");
        (ct, nonce.to_vec())
    }

    pub fn open(
        &self,
        tenant: Uuid,
        connection: Uuid,
        ct: &[u8],
        nonce: &[u8],
    ) -> Result<String, String> {
        let nonce: [u8; 12] = nonce.try_into().map_err(|_| "bad nonce".to_string())?;
        let aad = Self::aad(tenant, connection);
        let pt = self
            .0
            .decrypt(&Nonce::from(nonce), Payload { msg: ct, aad: &aad })
            .map_err(|_| {
                "the stored password could not be decrypted (wrong key or tampered row)".to_string()
            })?;
        String::from_utf8(pt).map_err(|_| "the stored password is not text".into())
    }
}

/// Random bytes from the operating system (the same source as the nonces).
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    OsRng.fill_bytes(&mut b);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SecretBox {
        SecretBox::from_base64(&base64::engine::general_purpose::STANDARD.encode([7u8; 32]))
            .unwrap()
    }

    #[test]
    fn round_trip_and_binding() {
        let (t, c, other) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let b = key();
        let (ct, n) = b.seal(t, c, "s3cret!");
        assert_eq!(b.open(t, c, &ct, &n).unwrap(), "s3cret!");
        assert!(!String::from_utf8_lossy(&ct).contains("s3cret"));
        assert!(
            b.open(t, other, &ct, &n).is_err(),
            "bound to the connection"
        );
        assert!(b.open(other, c, &ct, &n).is_err(), "bound to the tenant");
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(b.open(t, c, &bad, &n).is_err(), "tamper detected");
        let wrong =
            SecretBox::from_base64(&base64::engine::general_purpose::STANDARD.encode([8u8; 32]))
                .unwrap();
        assert!(wrong.open(t, c, &ct, &n).is_err(), "wrong key");
        let (ct2, n2) = b.seal(t, c, "s3cret!");
        assert_ne!((ct, n), (ct2, n2), "fresh nonce every time");
        assert!(SecretBox::from_base64("c2hvcnQ=").is_err());
        assert!(SecretBox::from_base64("not base64!").is_err());
    }
}
