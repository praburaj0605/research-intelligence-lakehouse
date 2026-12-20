//! Verified email domains (AM-2.5, TD-086). A domain is claimed with a token
//! the owner publishes as a DNS TXT record; only verified domains route sign-ins.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::TenantScope;
use serde::Serialize;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantDomain {
    pub domain: String,
    /// Publish this TXT record name and value, then verify.
    pub txt_name: String,
    pub txt_value: String,
    pub verified_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct Row {
    domain: String,
    token: String,
    verified_at: Option<DateTime<Utc>>,
}

fn view(r: Row) -> TenantDomain {
    TenantDomain {
        txt_name: format!("_rdl-verify.{}", r.domain),
        txt_value: format!("rdl-verify={}", r.token),
        domain: r.domain,
        verified_at: r.verified_at,
    }
}

/// `example.edu`, lower case, no leading `@`.
pub fn normalise(d: &str) -> Result<String, DbError> {
    let d = d.trim().trim_start_matches('@').to_lowercase();
    if d.len() > 253
        || !d.contains('.')
        || d.starts_with('.')
        || d.ends_with('.')
        || !d
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err(DbError::Invalid("enter a domain like example.edu".into()));
    }
    Ok(d)
}

impl Db {
    pub async fn list_domains(&self, scope: &TenantScope) -> DbResult<Vec<TenantDomain>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT domain, token, verified_at FROM tenant_domains WHERE tenant_id = $1 ORDER BY domain",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows.into_iter().map(view).collect())
    }

    /// Claim a domain: returns the TXT record to publish.
    pub async fn add_domain(&self, scope: &TenantScope, domain: &str) -> DbResult<TenantDomain> {
        let domain = normalise(domain)?;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let mut tx = self.tenant_tx(scope).await?;
        let r: Row = sqlx::query_as(
            "INSERT INTO tenant_domains (tenant_id, domain, token) VALUES ($1, $2, $3)
             ON CONFLICT (tenant_id, domain) DO UPDATE SET domain = EXCLUDED.domain
             RETURNING domain, token, verified_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(&domain)
        .bind(&token)
        .fetch_one(&mut *tx)
        .await?;
        let ev = AuditEvent::success("domain.add", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "domain": domain }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(view(r))
    }

    /// The token to look for, and whether the domain is already verified.
    pub async fn domain_token(
        &self,
        scope: &TenantScope,
        domain: &str,
    ) -> DbResult<(String, bool)> {
        let domain = normalise(domain)?;
        let mut tx = self.tenant_tx(scope).await?;
        let r: Option<(String, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT token, verified_at FROM tenant_domains WHERE tenant_id = $1 AND domain = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(&domain)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let (t, v) = r.ok_or(DbError::NotFound)?;
        Ok((t, v.is_some()))
    }

    /// Record that the DNS check passed.
    pub async fn mark_domain_verified(&self, scope: &TenantScope, domain: &str) -> DbResult<()> {
        let domain = normalise(domain)?;
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query("UPDATE tenant_domains SET verified_at = now() WHERE tenant_id = $1 AND domain = $2 AND verified_at IS NULL")
            .bind(scope.tenant_id.as_uuid())
            .bind(&domain)
            .execute(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if d.code().as_deref() == Some("23505") => {
                    DbError::Conflict("another organisation has already verified this domain".into())
                }
                _ => DbError::from_sqlx(e),
            })?;
        let ev = AuditEvent::success("domain.verify", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "domain": domain }));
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

    pub async fn remove_domain(&self, scope: &TenantScope, domain: &str) -> DbResult<()> {
        let domain = normalise(domain)?;
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM tenant_domains WHERE tenant_id = $1 AND domain = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(&domain)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("domain.remove", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "domain": domain }));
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

    /// Of these domains, the ones this organisation has not verified.
    pub async fn unverified_domains(
        &self,
        scope: &TenantScope,
        domains: &[String],
    ) -> DbResult<Vec<String>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v: Vec<String> = sqlx::query_scalar(
            "SELECT d FROM unnest($2::text[]) d WHERE NOT EXISTS (
                 SELECT 1 FROM tenant_domains WHERE tenant_id = $1 AND domain = d AND verified_at IS NOT NULL)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(domains)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}
