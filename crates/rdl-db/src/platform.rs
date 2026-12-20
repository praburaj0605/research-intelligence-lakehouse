//! Platform operations (AM-1, TD-072): platform roles, organisation
//! provisioning and lifecycle, and the platform audit log.
//!
//! Every operation is a SECURITY DEFINER function (migration 0041) that checks
//! the caller's platform role itself and writes its own audit events, so this
//! module only maps results and errors. Platform roles never read research data.

use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{TenantScope, UserId};
use serde::Serialize;
use uuid::Uuid;

pub const PLATFORM_ROLES: [&str; 4] = [
    "platform_owner",
    "platform_operator",
    "platform_auditor",
    "support",
];
pub const PLANS: [&str; 3] = ["standard", "research", "enterprise"];

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlatformTenant {
    pub id: Uuid,
    pub name: String,
    pub plan: String,
    /// `active`, `suspended`, `pending_deletion` or `erased`.
    pub status: String,
    pub status_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub status_changed_at: DateTime<Utc>,
    pub deletion_scheduled_at: Option<DateTime<Utc>>,
    /// An owner asked for deletion; the operator has not acted yet.
    pub deletion_requested_at: Option<DateTime<Utc>>,
    pub members: i64,
    pub workspaces: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlatformMember {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub role: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlatformAuditEntry {
    pub id: Uuid,
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub tenant_id: Option<Uuid>,
    pub outcome: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub metadata: serde_json::Value,
    pub occurred_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlatformUsage {
    pub tenant_id: Uuid,
    pub queries_today: i64,
    pub queries_7d: i64,
    pub last_query_at: Option<DateTime<Utc>>,
    pub active_users_7d: i64,
}

/// SQLSTATEs raised by the platform functions: 42501 no platform role,
/// 22023 invalid input, P0002 not found, 55P03 refused by a lifecycle rule.
fn plat(e: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(db) = &e {
        match db.code().as_deref() {
            Some("42501") => return DbError::Forbidden,
            Some("22023") => return DbError::Invalid(db.message().to_string()),
            Some("P0002") => return DbError::NotFound,
            Some("55P03") => return DbError::Conflict(db.message().to_string()),
            _ => {}
        }
    }
    DbError::from_sqlx(e)
}

impl Db {
    /// The caller's platform role, if any.
    pub async fn platform_role(&self, user: UserId) -> DbResult<Option<String>> {
        let mut tx = self.user_tx(user).await?;
        let r: Option<String> = sqlx::query_scalar("SELECT app_platform_role()")
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(r)
    }

    /// Operator action: make a person who has signed in once a platform owner.
    /// Run on the database owner's connection only (`rdl-api platform-owner`):
    /// the application role cannot do this. Returns `false` when nobody with
    /// that email has signed in yet.
    pub async fn grant_platform_owner_by_email(&self, email: &str) -> DbResult<bool> {
        let mut tx = self.pool().begin().await?;
        let uid: Option<(Uuid,)> = sqlx::query_as(
            "INSERT INTO platform_members (user_id, role, added_by)
             SELECT id, 'platform_owner', id FROM users WHERE lower(email) = lower($1)
             ON CONFLICT (user_id) DO UPDATE SET role = 'platform_owner'
             RETURNING user_id",
        )
        .bind(email.trim())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((uid,)) = uid else {
            return Ok(false);
        };
        sqlx::query(
            "INSERT INTO platform_audit_events (id, actor_id, action, tenant_id, outcome, metadata)
             VALUES (gen_random_uuid(), $1, 'platform_member.set', NULL, 'success',
                     jsonb_build_object('role', 'platform_owner', 'source', 'operator_command'))",
        )
        .bind(uid)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Set (or with `None` remove) a platform member's role by email.
    pub async fn platform_set_member(
        &self,
        user: UserId,
        email: &str,
        role: Option<&str>,
    ) -> DbResult<Uuid> {
        let mut tx = self.user_tx(user).await?;
        let id: Uuid = sqlx::query_scalar("SELECT platform_set_member($1, $2)")
            .bind(email)
            .bind(role)
            .fetch_one(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn platform_members(&self, user: UserId) -> DbResult<Vec<PlatformMember>> {
        let mut tx = self.user_tx(user).await?;
        let r = sqlx::query_as("SELECT * FROM platform_list_members()")
            .fetch_all(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(r)
    }

    pub async fn platform_tenants(&self, user: UserId) -> DbResult<Vec<PlatformTenant>> {
        let mut tx = self.user_tx(user).await?;
        let r = sqlx::query_as("SELECT * FROM platform_list_tenants()")
            .fetch_all(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(r)
    }

    /// Query counts per organisation (no research data).
    pub async fn platform_usage(&self, user: UserId) -> DbResult<Vec<PlatformUsage>> {
        let mut tx = self.user_tx(user).await?;
        let r = sqlx::query_as("SELECT * FROM platform_usage()")
            .fetch_all(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(r)
    }

    /// Create an organisation and invite its first admin by email.
    pub async fn platform_create_tenant(
        &self,
        user: UserId,
        name: &str,
        plan: &str,
        owner_email: &str,
    ) -> DbResult<Uuid> {
        if !PLANS.contains(&plan) {
            return Err(DbError::Invalid("plan".into()));
        }
        let mut tx = self.user_tx(user).await?;
        let id: Uuid = sqlx::query_scalar("SELECT platform_create_tenant($1, $2, $3)")
            .bind(name)
            .bind(plan)
            .bind(owner_email)
            .fetch_one(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn platform_set_tenant_status(
        &self,
        user: UserId,
        tenant: Uuid,
        status: &str,
        reason: Option<&str>,
    ) -> DbResult<String> {
        let mut tx = self.user_tx(user).await?;
        let s: String = sqlx::query_scalar("SELECT platform_set_tenant_status($1, $2, $3)")
            .bind(tenant)
            .bind(status)
            .bind(reason)
            .fetch_one(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(s)
    }

    pub async fn platform_audit(
        &self,
        user: UserId,
        limit: i32,
        before: Option<DateTime<Utc>>,
    ) -> DbResult<Vec<PlatformAuditEntry>> {
        let mut tx = self.user_tx(user).await?;
        let r = sqlx::query_as("SELECT * FROM platform_list_audit($1, $2)")
            .bind(limit)
            .bind(before)
            .fetch_all(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(r)
    }

    /// Lifecycle status of the organisation in scope (a member can read it).
    pub async fn tenant_status(&self, scope: &TenantScope) -> DbResult<String> {
        let mut tx = self.tenant_tx(scope).await?;
        let s: Option<String> = sqlx::query_scalar("SELECT tenant_status($1)")
            .bind(scope.tenant_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        s.ok_or(DbError::NotFound)
    }
}

impl Db {
    /// The pending invitation for `email` in a freshly provisioned
    /// organisation (platform operators only; they are not members).
    pub async fn pending_invitation_id(
        &self,
        user: UserId,
        tenant: uuid::Uuid,
        email: &str,
    ) -> DbResult<Option<uuid::Uuid>> {
        let mut tx = self.user_tx(user).await?;
        let id = sqlx::query_scalar("SELECT platform_pending_invitation($1, $2)")
            .bind(tenant)
            .bind(email)
            .fetch_one(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(id)
    }
}

impl Db {
    /// Whether `user` is current platform staff able to provision (worker use:
    /// lets a job queued by an operator for an organisation they are not in run).
    pub async fn is_platform_actor(&self, user: UserId) -> DbResult<bool> {
        let b: bool = sqlx::query_scalar("SELECT app_job_platform_actor($1)")
            .bind(user.as_uuid())
            .fetch_one(self.pool())
            .await?;
        Ok(b)
    }
}
