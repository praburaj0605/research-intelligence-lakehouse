//! Access reviews (AM-5.2, TD-082): an owner starts a review, which lists
//! everyone with elevated access and every guest; each is kept or removed by
//! someone other than themselves; the review closes when all are decided.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::TenantScope;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReviewItem {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub role: String,
    pub is_owner: bool,
    pub is_guest: bool,
    /// `keep`, `remove`, or absent while undecided.
    pub decision: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AccessReview {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    pub items: Vec<ReviewItem>,
}

impl Db {
    /// Start a review. One open review per organisation.
    pub async fn start_access_review(&self, scope: &TenantScope) -> DbResult<AccessReview> {
        let mut tx = self.tenant_tx(scope).await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO access_reviews (tenant_id, created_by) VALUES ($1, $2) RETURNING id",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.code().as_deref() == Some("23505") => {
                DbError::Conflict("a review is already open; finish it first".into())
            }
            _ => DbError::from_sqlx(e),
        })?;
        let n = sqlx::query(
            "INSERT INTO access_review_items (review_id, tenant_id, user_id, role, is_owner, is_guest)
             SELECT $1, tenant_id, user_id, role, is_owner, is_guest FROM memberships
              WHERE tenant_id = $2
                AND (is_owner OR is_guest OR role IN ('tenant_admin', 'workspace_owner', 'data_steward'))",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            sqlx::query("UPDATE access_reviews SET closed_at = now() WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let ev = AuditEvent::success("access_review.start", "access_review", id)
            .with_metadata(serde_json::json!({ "items": n }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_access_review(scope, id).await
    }

    pub async fn get_access_review(&self, scope: &TenantScope, id: Uuid) -> DbResult<AccessReview> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = load(&mut tx, scope, id).await?;
        tx.commit().await?;
        Ok(r)
    }

    /// The latest review (open or closed), if any.
    pub async fn latest_access_review(
        &self,
        scope: &TenantScope,
    ) -> DbResult<Option<AccessReview>> {
        let mut tx = self.tenant_tx(scope).await?;
        let id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM access_reviews WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        let r = match id {
            Some(i) => Some(load(&mut tx, scope, i).await?),
            None => None,
        };
        tx.commit().await?;
        Ok(r)
    }

    /// Keep or remove one person. Nobody decides their own access. Removing
    /// goes through the normal member removal (last admin and owner rules hold)
    /// and is refused, undecided, if that refuses.
    pub async fn decide_review_item(
        &self,
        scope: &TenantScope,
        review: Uuid,
        user: Uuid,
        remove: bool,
    ) -> DbResult<AccessReview> {
        if user == scope.actor.as_uuid() {
            return Err(DbError::Forbidden);
        }
        {
            let mut tx = self.tenant_tx(scope).await?;
            let open: Option<(Option<String>,)> = sqlx::query_as(
                "SELECT i.decision FROM access_review_items i JOIN access_reviews r ON r.id = i.review_id
                  WHERE i.review_id = $1 AND i.user_id = $2 AND r.closed_at IS NULL",
            )
            .bind(review)
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?;
            tx.commit().await?;
            match open {
                None => return Err(DbError::NotFound),
                Some((Some(_),)) => return Err(DbError::Conflict("already decided".into())),
                Some((None,)) => {}
            }
        }
        if remove {
            self.remove_tenant_member(scope, user).await?;
        }
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "UPDATE access_review_items SET decision = $3, decided_by = $4, decided_at = now()
              WHERE review_id = $1 AND user_id = $2 AND decision IS NULL",
        )
        .bind(review)
        .bind(user)
        .bind(if remove { "remove" } else { "keep" })
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE access_reviews SET closed_at = now() WHERE id = $1 AND closed_at IS NULL
                AND NOT EXISTS (SELECT 1 FROM access_review_items WHERE review_id = $1 AND decision IS NULL)",
        )
        .bind(review)
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("access_review.decide", "access_review", review)
            .with_metadata(serde_json::json!({ "user": user, "decision": if remove { "remove" } else { "keep" } }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        let r = load(&mut tx, scope, review).await?;
        tx.commit().await?;
        Ok(r)
    }
}

async fn load(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &TenantScope,
    id: Uuid,
) -> DbResult<AccessReview> {
    let head: Option<(DateTime<Utc>, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT created_at, closed_at FROM access_reviews WHERE tenant_id = $1 AND id = $2",
    )
    .bind(scope.tenant_id.as_uuid())
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let (created_at, closed_at) = head.ok_or(DbError::NotFound)?;
    let items = sqlx::query_as(
        "SELECT i.user_id, u.email, i.role, i.is_owner, i.is_guest, i.decision, i.decided_at
           FROM access_review_items i JOIN users u ON u.id = i.user_id
          WHERE i.review_id = $1 ORDER BY u.email",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(AccessReview {
        id,
        created_at,
        closed_at,
        items,
    })
}
