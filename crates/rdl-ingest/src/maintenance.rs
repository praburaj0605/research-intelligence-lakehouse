//! Periodic maintenance run by the worker (KI-017): close abandoned upload
//! sessions and delete their staging parts. Parts are deleted *before* the
//! session is marked aborted, so a crash in between only causes a harmless
//! re-delete on the next run.

use rdl_core::{ProjectId, TenantId};
use rdl_db::Db;
use rdl_storage::{ObjectKey, Storage, Zone};

/// Returns the number of sessions closed.
pub async fn expire_uploads(db: &Db, storage: &Storage) -> anyhow_like::Result<usize> {
    let mut closed = 0;
    for u in db.find_expired_uploads(200).await? {
        let mut ok = true;
        for n in &u.part_numbers {
            let key = ObjectKey::for_maintenance(
                TenantId(u.tenant_id),
                ProjectId(u.project_id),
                Zone::Staging,
                &format!("uploads/{}/part-{n:05}", u.session_id),
            )?;
            if let Err(e) = storage.delete(&key).await {
                tracing::warn!(error = %e, session = %u.session_id, "could not delete an abandoned upload part");
                ok = false;
            }
        }
        if ok && db.mark_upload_expired(&u).await? {
            closed += 1;
        }
    }
    Ok(closed)
}

/// Tiny local error type so this crate doesn't need `anyhow`.
pub mod anyhow_like {
    #[derive(Debug, thiserror::Error)]
    pub enum Error {
        #[error(transparent)]
        Db(#[from] rdl_db::DbError),
        #[error(transparent)]
        Storage(#[from] rdl_storage::StorageError),
    }
    pub type Result<T> = std::result::Result<T, Error>;
}
