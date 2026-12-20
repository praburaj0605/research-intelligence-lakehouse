//! Layered policy (AM-4.4, TD-084). A platform rule beats an organisation's
//! choice; an organisation may be stricter, never looser.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::{TenantScope, UserId};
use serde::Serialize;

/// Rules set by the platform. `None` = no rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlatformPolicy {
    /// `Some(false)`: downloads are off everywhere.
    pub export: Option<bool>,
    /// `Some(false)`: the copilot is off everywhere.
    pub ai: Option<bool>,
    /// `Some(true)`: every sign-in must carry MFA.
    pub mfa: Option<bool>,
    /// Largest archive retention (days) an organisation may choose.
    pub retention_max_days: Option<i32>,
}

/// One setting as an organisation sees it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PolicyItem<T> {
    /// What applies to this organisation now.
    pub effective: T,
    /// True when a platform rule decides it and the organisation cannot change it.
    pub locked_by_platform: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EffectivePolicy {
    pub export_allowed: PolicyItem<bool>,
    pub ai_allowed: PolicyItem<bool>,
    pub mfa_required: PolicyItem<bool>,
    /// The organisation's archive retention in days (null = kept), and the platform's largest allowed value, if any.
    pub retention_days: Option<i32>,
    pub retention_max_days: Option<i32>,
}

impl Db {
    pub async fn platform_policy(&self) -> DbResult<PlatformPolicy> {
        let rows: Vec<(String, Option<bool>, Option<i32>)> =
            sqlx::query_as("SELECT key, bool_value, int_value FROM app_platform_policy()")
                .fetch_all(self.pool())
                .await?;
        let mut p = PlatformPolicy::default();
        for (k, b, i) in rows {
            match k.as_str() {
                "export" => p.export = b,
                "ai" => p.ai = b,
                "mfa" => p.mfa = b,
                "retention" => p.retention_max_days = i,
                _ => {}
            }
        }
        Ok(p)
    }

    /// Platform operators: set a rule, or clear it with both values null.
    pub async fn set_platform_policy(
        &self,
        user: UserId,
        key: &str,
        b: Option<bool>,
        i: Option<i32>,
    ) -> DbResult<()> {
        let mut tx = self.user_tx(user).await?;
        sqlx::query("SELECT platform_policy_set($1, $2, $3)")
            .bind(key)
            .bind(b)
            .bind(i)
            .execute(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if d.code().as_deref() == Some("42501") => {
                    DbError::Forbidden
                }
                sqlx::Error::Database(d) if d.code().as_deref() == Some("22023") => {
                    DbError::Invalid(d.message().to_string())
                }
                sqlx::Error::Database(d) if d.code().as_deref() == Some("23514") => {
                    DbError::Invalid("that value is not valid for this rule".into())
                }
                _ => DbError::from_sqlx(e),
            })?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn org_mfa_required(&self, scope: &TenantScope) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let v: bool = sqlx::query_scalar("SELECT mfa_required FROM tenants WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Whether sign-ins into this organisation must carry MFA.
    pub async fn mfa_required(&self, scope: &TenantScope) -> DbResult<bool> {
        if self.platform_policy().await?.mfa == Some(true) {
            return Ok(true);
        }
        self.org_mfa_required(scope).await
    }

    pub async fn export_allowed(&self, scope: &TenantScope) -> DbResult<bool> {
        if self.platform_policy().await?.export == Some(false) {
            return Ok(false);
        }
        Ok(self.tenant_quotas(scope).await?.allow_export)
    }

    pub async fn ai_allowed_by_platform(&self) -> DbResult<bool> {
        Ok(self.platform_policy().await?.ai != Some(false))
    }

    /// An organisation turns MFA on or off for itself (owners).
    pub async fn set_org_mfa(&self, scope: &TenantScope, required: bool) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query("UPDATE tenants SET mfa_required = $2 WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .bind(required)
            .execute(&mut *tx)
            .await?;
        let ev = AuditEvent::success("tenant.mfa_required", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "required": required }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn effective_policy(&self, scope: &TenantScope) -> DbResult<EffectivePolicy> {
        let p = self.platform_policy().await?;
        let q = self.tenant_quotas(scope).await?;
        let org_mfa = self.org_mfa_required(scope).await?;
        let ai_org = self.ai_policy(scope).await?.enabled;
        Ok(EffectivePolicy {
            export_allowed: PolicyItem {
                effective: p.export != Some(false) && q.allow_export,
                locked_by_platform: p.export == Some(false),
            },
            ai_allowed: PolicyItem {
                effective: p.ai != Some(false) && ai_org,
                locked_by_platform: p.ai == Some(false),
            },
            mfa_required: PolicyItem {
                effective: p.mfa == Some(true) || org_mfa,
                locked_by_platform: p.mfa == Some(true),
            },
            retention_days: q.archive_retention_days,
            retention_max_days: p.retention_max_days,
        })
    }
}
