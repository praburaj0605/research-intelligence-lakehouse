//! Tenant query policy and quotas (US-6.5).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::TenantScope;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantQuotas {
    /// Queries (interactive and background) per UTC day; null = unlimited.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub queries_per_day: Option<i32>,
    /// Concurrent interactive queries; null = platform default.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub max_concurrent_queries: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub max_interactive_rows: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub max_job_rows: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub query_memory_mb: Option<i32>,
    /// Whether results may be downloaded (CSV export).
    #[serde(default = "yes")]
    pub allow_export: bool,
    /// Archived projects are deleted this many days after archiving; null = kept (US-10.3).
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub archive_retention_days: Option<i32>,
}

fn yes() -> bool {
    true
}

/// Ceilings a plan puts on what an organisation may set for itself (AM-4.1,
/// TD-075); `None` means the plan sets no limit of its own.
pub fn plan_ceilings(plan: &str) -> TenantQuotas {
    let (q, c, r, j, m) = match plan {
        "standard" => (5_000, 8, 1_000_000, 50_000_000_i64, 4_096),
        "research" => (50_000, 32, 10_000_000, 500_000_000_i64, 16_384),
        _ => {
            return TenantQuotas {
                allow_export: true,
                ..Default::default()
            };
        }
    };
    TenantQuotas {
        queries_per_day: Some(q),
        max_concurrent_queries: Some(c),
        max_interactive_rows: Some(r),
        max_job_rows: Some(j),
        query_memory_mb: Some(m),
        allow_export: true,
        archive_retention_days: None,
    }
}

/// Names the first quota in `q` that is above the plan's ceiling.
pub fn exceeds_ceiling(q: &TenantQuotas, ceil: &TenantQuotas) -> Option<&'static str> {
    fn over<T: PartialOrd>(v: Option<T>, c: Option<T>) -> bool {
        matches!((v, c), (Some(v), Some(c)) if v > c)
    }
    if over(q.queries_per_day, ceil.queries_per_day) {
        Some("queries_per_day")
    } else if over(q.max_concurrent_queries, ceil.max_concurrent_queries) {
        Some("max_concurrent_queries")
    } else if over(q.max_interactive_rows, ceil.max_interactive_rows) {
        Some("max_interactive_rows")
    } else if over(q.max_job_rows, ceil.max_job_rows) {
        Some("max_job_rows")
    } else if over(q.query_memory_mb, ceil.query_memory_mb) {
        Some("query_memory_mb")
    } else {
        None
    }
}

impl Db {
    /// The tenant's quotas (defaults when never set).
    pub async fn tenant_quotas(&self, scope: &TenantScope) -> DbResult<TenantQuotas> {
        let mut tx = self.tenant_tx(scope).await?;
        let q = sqlx::query_as::<_, TenantQuotas>(
            "SELECT queries_per_day, max_concurrent_queries, max_interactive_rows, max_job_rows, query_memory_mb, allow_export,
                    archive_retention_days
             FROM tenant_quotas WHERE tenant_id = $1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(q.unwrap_or(TenantQuotas {
            allow_export: true,
            ..Default::default()
        }))
    }

    /// Replace the tenant's quotas (caller must be authorized as tenant admin).
    pub async fn set_tenant_quotas(
        &self,
        scope: &TenantScope,
        q: &TenantQuotas,
    ) -> DbResult<TenantQuotas> {
        let mut tx = self.tenant_tx(scope).await?;
        let plan: String = sqlx::query_scalar("SELECT plan FROM tenants WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        if let Some(cap) = self.platform_policy().await?.retention_max_days
            && q.archive_retention_days.is_none_or(|d| d > cap)
        {
            return Err(DbError::Invalid(format!(
                "archive_retention_days must be set and at most {cap} (platform rule)"
            )));
        }
        if let Some(f) = exceeds_ceiling(q, &plan_ceilings(&plan)) {
            return Err(DbError::Invalid(format!(
                "{f} is above the limit of the {plan} plan"
            )));
        }
        sqlx::query(
            "INSERT INTO tenant_quotas (tenant_id, queries_per_day, max_concurrent_queries, max_interactive_rows,
                                        max_job_rows, query_memory_mb, allow_export, updated_by, archive_retention_days)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (tenant_id) DO UPDATE SET
                 queries_per_day = EXCLUDED.queries_per_day, max_concurrent_queries = EXCLUDED.max_concurrent_queries,
                 max_interactive_rows = EXCLUDED.max_interactive_rows, max_job_rows = EXCLUDED.max_job_rows,
                 query_memory_mb = EXCLUDED.query_memory_mb, allow_export = EXCLUDED.allow_export,
                 archive_retention_days = EXCLUDED.archive_retention_days,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(q.queries_per_day)
        .bind(q.max_concurrent_queries)
        .bind(q.max_interactive_rows)
        .bind(q.max_job_rows)
        .bind(q.query_memory_mb)
        .bind(q.allow_export)
        .bind(scope.actor.as_uuid())
        .bind(q.archive_retention_days)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("tenant_quotas.update", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::to_value(q).unwrap_or_default());
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.tenant_quotas(scope).await
    }

    /// Queries the tenant ran since 00:00 UTC.
    pub async fn queries_today(&self, scope: &TenantScope) -> DbResult<i64> {
        let mut tx = self.tenant_tx(scope).await?;
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM query_runs WHERE tenant_id = $1
               AND created_at >= date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceilings_bind_explicit_values_only() {
        let std = plan_ceilings("standard");
        let ok = TenantQuotas {
            queries_per_day: Some(5_000),
            allow_export: true,
            ..Default::default()
        };
        assert_eq!(exceeds_ceiling(&ok, &std), None);
        let big = TenantQuotas {
            max_job_rows: Some(50_000_001),
            ..ok.clone()
        };
        assert_eq!(exceeds_ceiling(&big, &std), Some("max_job_rows"));
        assert_eq!(
            exceeds_ceiling(&TenantQuotas::default(), &std),
            None,
            "null = platform default"
        );
        assert_eq!(exceeds_ceiling(&big, &plan_ceilings("enterprise")), None);
    }
}
