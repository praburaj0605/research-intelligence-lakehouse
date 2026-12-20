//! Fair share, project budgets and usage (AM-4.2, AM-4.3, TD-083). All counts
//! come from `query_runs` since 00:00 UTC, the same as the organisation quota.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

/// At this share of a limit, usage is flagged.
pub const ALERT_PERCENT: i64 = 80;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UsageLine {
    pub id: Uuid,
    pub name: String,
    pub queries: i64,
    /// The limit that applies to this line, if any.
    pub limit: Option<i32>,
    /// Queries as a percentage of the limit; null without a limit.
    pub percent: Option<i64>,
    /// True at 80 percent of the limit or above.
    pub alert: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Usage {
    pub queries: i64,
    pub limit: Option<i32>,
    pub percent: Option<i64>,
    pub alert: bool,
    pub per_user_limit: Option<i32>,
    pub users: Vec<UsageLine>,
    pub projects: Vec<UsageLine>,
}

fn pct(n: i64, limit: Option<i32>) -> (Option<i64>, bool) {
    match limit {
        Some(l) if l > 0 => {
            let p = n * 100 / l as i64;
            (Some(p), p >= ALERT_PERCENT)
        }
        _ => (None, false),
    }
}

/// 00:00 UTC today.
fn since() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .map(|t| t.and_utc())
        .unwrap_or_default()
}

impl Db {
    pub async fn fair_share(&self, scope: &TenantScope) -> DbResult<Option<i32>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v: Option<Option<i32>> = sqlx::query_scalar(
            "SELECT per_user_queries_per_day FROM tenant_quotas WHERE tenant_id = $1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v.flatten())
    }

    /// Set the per-person daily limit. It cannot exceed the organisation's own.
    pub async fn set_fair_share(&self, scope: &TenantScope, limit: Option<i32>) -> DbResult<()> {
        if limit.is_some_and(|l| l < 1) {
            return Err(DbError::Invalid("the limit must be at least 1".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let org: Option<Option<i32>> =
            sqlx::query_scalar("SELECT queries_per_day FROM tenant_quotas WHERE tenant_id = $1")
                .bind(scope.tenant_id.as_uuid())
                .fetch_optional(&mut *tx)
                .await?;
        if let (Some(l), Some(Some(o))) = (limit, org)
            && l > o
        {
            return Err(DbError::Invalid(format!(
                "a person's limit cannot exceed the organisation's {o} queries a day"
            )));
        }
        sqlx::query(
            "INSERT INTO tenant_quotas (tenant_id, per_user_queries_per_day, updated_by) VALUES ($1, $2, $3)
             ON CONFLICT (tenant_id) DO UPDATE SET per_user_queries_per_day = EXCLUDED.per_user_queries_per_day,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(limit)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success(
            "tenant_quotas.fair_share",
            "tenant",
            scope.tenant_id.as_uuid(),
        )
        .with_metadata(serde_json::json!({ "per_user_queries_per_day": limit }));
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

    pub async fn set_project_budget(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        limit: Option<i32>,
    ) -> DbResult<()> {
        if limit.is_some_and(|l| l < 1) {
            return Err(DbError::Invalid("the budget must be at least 1".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE projects SET queries_per_day = $3 WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.0)
        .bind(limit)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("project.budget", "project", project.0)
            .with_metadata(serde_json::json!({ "queries_per_day": limit }));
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

    /// Which limit, if any, this person's next query would break: the person's
    /// own share, or the project's budget. Returns a message for the caller.
    pub async fn budget_breach(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Option<String>> {
        let mut tx = self.tenant_tx(scope).await?;
        let row: (Option<i32>, i64, Option<i32>, i64) = sqlx::query_as(
            "SELECT
               (SELECT per_user_queries_per_day FROM tenant_quotas WHERE tenant_id = $1),
               (SELECT count(*) FROM query_runs WHERE tenant_id = $1 AND actor_id = $3 AND created_at >= $4),
               (SELECT queries_per_day FROM projects WHERE tenant_id = $1 AND id = $2),
               (SELECT count(*) FROM query_runs WHERE tenant_id = $1 AND project_id = $2 AND created_at >= $4)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.0)
        .bind(scope.actor.as_uuid())
        .bind(since())
        .fetch_one(&mut *tx)
        .await?;
        let (user_limit, user_n, budget, project_n) = row;
        tx.commit().await?;
        if let Some(l) = user_limit
            && user_n >= l as i64
        {
            return Ok(Some(format!(
                "You have used your {l} queries for today (UTC)."
            )));
        }
        if let Some(b) = budget
            && project_n >= b as i64
        {
            return Ok(Some(format!(
                "This project has used its {b} queries for today (UTC)."
            )));
        }
        Ok(None)
    }

    pub async fn usage(&self, scope: &TenantScope) -> DbResult<Usage> {
        let mut tx = self.tenant_tx(scope).await?;
        let (org_limit, per_user): (Option<i32>, Option<i32>) = sqlx::query_as(
            "SELECT queries_per_day, per_user_queries_per_day FROM tenant_quotas WHERE tenant_id = $1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or((None, None));
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM query_runs WHERE tenant_id = $1 AND created_at >= $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(since())
        .fetch_one(&mut *tx)
        .await?;
        let users: Vec<(Uuid, Option<String>, i64)> = sqlx::query_as(
            "SELECT q.actor_id, u.email, count(*) FROM query_runs q JOIN users u ON u.id = q.actor_id
              WHERE q.tenant_id = $1 AND q.created_at >= $2
              GROUP BY q.actor_id, u.email ORDER BY count(*) DESC, u.email LIMIT 20",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(since())
        .fetch_all(&mut *tx)
        .await?;
        let projects: Vec<(Uuid, String, Option<i32>, i64)> = sqlx::query_as(
            "SELECT p.id, p.title, p.queries_per_day, count(q.id) FROM projects p
               LEFT JOIN query_runs q ON q.project_id = p.id AND q.tenant_id = p.tenant_id AND q.created_at >= $2
              WHERE p.tenant_id = $1 AND p.archived_at IS NULL
              GROUP BY p.id, p.title, p.queries_per_day
             HAVING count(q.id) > 0 OR p.queries_per_day IS NOT NULL
              ORDER BY count(q.id) DESC, p.title LIMIT 50",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(since())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let line = |id, name: String, n, limit: Option<i32>| {
            let (percent, alert) = pct(n, limit);
            UsageLine {
                id,
                name,
                queries: n,
                limit,
                percent,
                alert,
            }
        };
        let (percent, alert) = pct(total, org_limit);
        Ok(Usage {
            queries: total,
            limit: org_limit,
            percent,
            alert,
            per_user_limit: per_user,
            users: users
                .into_iter()
                .map(|(id, e, n)| line(id, e.unwrap_or_default(), n, per_user))
                .collect(),
            projects: projects
                .into_iter()
                .map(|(id, name, b, n)| line(id, name, n, b))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_starts_at_eighty_percent() {
        assert_eq!(pct(79, Some(100)), (Some(79), false));
        assert_eq!(pct(80, Some(100)), (Some(80), true));
        assert_eq!(pct(5, None), (None, false));
    }
}
