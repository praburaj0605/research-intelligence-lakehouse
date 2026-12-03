//! SCIM 2.0 provisioning (EN-5.4, TD-062): tokens and provisioned users.
//! A provisioned user is an email the identity provider manages. Active:
//! invited (joins on first sign-in, role from the SSO mapping or read-only).
//! Inactive or deleted: membership removed and invitation withdrawn, at once.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{Role, TenantScope};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Tokens per organisation.
pub const MAX_SCIM_TOKENS: i64 = 10;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ScimToken {
    pub id: Uuid,
    pub name: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
pub struct ScimUser {
    pub id: Uuid,
    pub user_name: String,
    pub external_id: Option<String>,
    pub display_name: Option<String>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Fields the identity provider sends for a user.
#[derive(Debug, Clone)]
pub struct ScimUserInput<'a> {
    pub user_name: &'a str,
    pub external_id: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub active: bool,
}

pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn valid_email(e: &str) -> bool {
    e.len() <= 320
        && !e.contains(char::is_whitespace)
        && e.split_once('@').is_some_and(|(l, d)| {
            !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
        })
}

impl Db {
    pub async fn list_scim_tokens(&self, scope: &TenantScope) -> DbResult<Vec<ScimToken>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as::<_, ScimToken>(
            "SELECT id, name, created_by, created_at, last_used_at FROM scim_tokens WHERE tenant_id = $1 ORDER BY created_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Store a new token's hash (the caller generated the token and shows it once). Audited.
    pub async fn create_scim_token(
        &self,
        scope: &TenantScope,
        name: &str,
        token: &str,
    ) -> DbResult<ScimToken> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(DbError::Invalid("name".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM scim_tokens WHERE tenant_id = $1")
            .bind(scope.tenant_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        if n >= MAX_SCIM_TOKENS {
            return Err(DbError::Conflict(format!(
                "An organisation can have at most {MAX_SCIM_TOKENS} provisioning tokens."
            )));
        }
        let row = sqlx::query_as::<_, ScimToken>(
            "INSERT INTO scim_tokens (id, tenant_id, name, token_sha256, created_by) VALUES ($1, $2, $3, $4, $5)
             RETURNING id, name, created_by, created_at, last_used_at",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(name)
        .bind(token_hash(token))
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &AuditEvent::success("scim_token.create", "scim_token", row.id),
        )
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    pub async fn delete_scim_token(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM scim_tokens WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &AuditEvent::success("scim_token.delete", "scim_token", id),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The organisation and creating admin for a token, or `None`.
    pub async fn scim_token_owner(&self, token: &str) -> DbResult<Option<(Uuid, Uuid, Uuid)>> {
        Ok(sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            "SELECT tenant_id, token_id, created_by FROM app_scim_token($1)",
        )
        .bind(token_hash(token))
        .fetch_optional(self.pool())
        .await?)
    }

    pub async fn list_scim_users(
        &self,
        scope: &TenantScope,
        user_name: Option<&str>,
        offset: i64,
        limit: i64,
    ) -> DbResult<(i64, Vec<ScimUser>)> {
        let filter = user_name.map(|u| u.trim().to_lowercase());
        let mut tx = self.tenant_tx(scope).await?;
        let total: i64 = sqlx::query_scalar("SELECT count(*) FROM scim_users WHERE tenant_id = $1 AND ($2::text IS NULL OR user_name = $2)")
            .bind(scope.tenant_id.as_uuid())
            .bind(&filter)
            .fetch_one(&mut *tx)
            .await?;
        let rows = sqlx::query_as::<_, ScimUser>(
            "SELECT id, user_name, external_id, display_name, active, created_at, updated_at FROM scim_users
              WHERE tenant_id = $1 AND ($2::text IS NULL OR user_name = $2) ORDER BY created_at, id OFFSET $3 LIMIT $4",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(&filter)
        .bind(offset.max(0))
        .bind(limit.clamp(0, 200))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((total, rows))
    }

    pub async fn get_scim_user(&self, scope: &TenantScope, id: Uuid) -> DbResult<ScimUser> {
        let mut tx = self.tenant_tx(scope).await?;
        let row = sqlx::query_as::<_, ScimUser>(
            "SELECT id, user_name, external_id, display_name, active, created_at, updated_at FROM scim_users WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(row)
    }

    /// Create (`id: None`) or replace a provisioned user, then apply its state
    /// to membership. A user name already provisioned is a conflict.
    pub async fn put_scim_user(
        &self,
        scope: &TenantScope,
        id: Option<Uuid>,
        u: &ScimUserInput<'_>,
    ) -> DbResult<ScimUser> {
        let user_name = u.user_name.trim().to_lowercase();
        if !valid_email(&user_name) {
            return Err(DbError::Invalid(
                "userName must be the person's email address".into(),
            ));
        }
        let clip = |s: Option<&str>| s.map(|x| x.chars().take(255).collect::<String>());
        let mut tx = self.tenant_tx(scope).await?;
        let previous: Option<String> = match id {
            Some(id) => Some(
                sqlx::query_scalar(
                    "SELECT user_name FROM scim_users WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(DbError::NotFound)?,
            ),
            None => None,
        };
        let row = sqlx::query_as::<_, ScimUser>(
            "INSERT INTO scim_users (id, tenant_id, user_name, external_id, display_name, active) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (id) DO UPDATE SET user_name = EXCLUDED.user_name, external_id = EXCLUDED.external_id,
                 display_name = EXCLUDED.display_name, active = EXCLUDED.active, updated_at = now()
             RETURNING id, user_name, external_id, display_name, active, created_at, updated_at",
        )
        .bind(id.unwrap_or_else(Uuid::now_v7))
        .bind(scope.tenant_id.as_uuid())
        .bind(&user_name)
        .bind(clip(u.external_id))
        .bind(clip(u.display_name))
        .bind(u.active)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Conflict(_) => DbError::Conflict("That userName is already provisioned.".into()),
            other => other,
        })?;
        let action = if id.is_some() {
            "scim_user.update"
        } else {
            "scim_user.create"
        };
        let ev = AuditEvent::success(action, "scim_user", row.id)
            .with_metadata(serde_json::json!({ "active": row.active }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        // A renamed user stops having access under the old address.
        if let Some(old) = previous.filter(|o| *o != row.user_name) {
            self.scim_revoke(scope, &old).await?;
        }
        if row.active {
            self.scim_grant(scope, &row.user_name).await?
        } else {
            self.scim_revoke(scope, &row.user_name).await?
        }
        Ok(row)
    }

    pub async fn delete_scim_user(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let user_name: String = sqlx::query_scalar(
            "DELETE FROM scim_users WHERE tenant_id = $1 AND id = $2 RETURNING user_name",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &AuditEvent::success("scim_user.delete", "scim_user", id),
        )
        .await?;
        tx.commit().await?;
        self.scim_revoke(scope, &user_name).await
    }

    /// Active: invite unless already a member (role from the SSO mapping's
    /// domain role, else read-only; sign-in may then map groups to roles).
    async fn scim_grant(&self, scope: &TenantScope, email: &str) -> DbResult<()> {
        let members = self.list_tenant_members(scope).await?;
        if members.members.iter().any(|m| {
            m.email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(email))
        }) {
            return Ok(());
        }
        let role = self
            .sso_mapping(scope)
            .await?
            .domain_role
            .as_deref()
            .and_then(Role::parse)
            .filter(|r| *r != Role::PlatformAdmin && *r != Role::TenantAdmin)
            .unwrap_or(Role::ReadOnly);
        self.invite_member(scope, email, role).await.map(|_| ())
    }

    /// Inactive or deleted: withdraw any invitation and remove the membership.
    async fn scim_revoke(&self, scope: &TenantScope, email: &str) -> DbResult<()> {
        match self.revoke_invitation(scope, email).await {
            Ok(()) | Err(DbError::NotFound) => {}
            Err(e) => return Err(e),
        }
        let members = self.list_tenant_members(scope).await?;
        if let Some(m) = members.members.iter().find(|m| {
            m.email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(email))
        }) {
            self.remove_tenant_member(scope, m.user_id).await?;
        }
        Ok(())
    }
}
