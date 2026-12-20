//! C2: a person's own data export (migration 0059).

use crate::{Db, DbResult};
use rdl_core::UserId;

impl Db {
    /// Everything the platform holds about this person, as one JSON document. The database
    /// function reads the caller from the session, so it cannot describe anyone else.
    pub async fn user_export(&self, user: UserId) -> DbResult<serde_json::Value> {
        let mut tx = self.user_tx(user).await?;
        let v: serde_json::Value = sqlx::query_scalar("SELECT app_user_export()")
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(v)
    }
}
