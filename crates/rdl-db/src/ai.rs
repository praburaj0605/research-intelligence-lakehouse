//! AI copilot state: tenant AI policy, runs and their execution trace (M4).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const AI_PLAN_JOB: &str = "copilot.plan";
pub const AI_EXECUTE_JOB: &str = "copilot.execute";
/// Interprets the evidence once the run's statistics run has finished.
pub const AI_INTERPRET_JOB: &str = "copilot.interpret";

#[derive(Debug, Clone, Default, Serialize, Deserialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AiPolicy {
    /// The copilot is off until a tenant admin turns it on.
    pub enabled: bool,
    /// Send example values (most frequent values) to the model. When false,
    /// the model sees only schemas and aggregate statistics.
    pub allow_sample_values: bool,
    /// Copilot questions per UTC day; null = unlimited.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub runs_per_day: Option<i32>,
    /// One of the deployment's named providers (`GET /v1/ai/providers`); null = the deployment default.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AiRun {
    pub id: Uuid,
    pub project_id: Uuid,
    pub actor_id: Uuid,
    pub question: String,
    /// `planning`, `awaiting_approval`, `executing`, `succeeded`, `failed`, `rejected` or `cancelled`.
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub category: Option<String>,
    /// The proposed analysis plan (steps, datasets, assumptions).
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<std::collections::HashMap<String, serde_json::Value>>))]
    pub plan: Option<serde_json::Value>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub sql_text: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub query_run_id: Option<Uuid>,
    /// The evidence-linked answer (claims, verification, limitations).
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<std::collections::HashMap<String, serde_json::Value>>))]
    pub answer: Option<serde_json::Value>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub error_message: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    /// The statistics run of the approved analysis, if the plan proposed one.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub stats_run_id: Option<Uuid>,
    /// The named AI provider this run uses, fixed when it was asked; null = the deployment default.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub provider: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip)]
    pub tenant_id: Uuid,
    /// Evidence held between the query and the interpretation (internal).
    #[serde(skip)]
    pub draft: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AiStep {
    pub seq: i32,
    /// `llm`, `validation` or `tool`.
    pub kind: String,
    pub name: String,
    pub ok: bool,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub model: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub input_tokens: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub output_tokens: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub latency_ms: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub prompt_sha256: Option<String>,
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, serde_json::Value>))]
    pub detail: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// A step to record.
#[derive(Debug, Clone, Default)]
pub struct NewAiStep<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub ok: bool,
    pub model: Option<&'a str>,
    pub input_tokens: Option<i32>,
    pub output_tokens: Option<i32>,
    pub latency_ms: Option<i32>,
    pub prompt_sha256: Option<&'a str>,
    pub detail: serde_json::Value,
}

async fn enqueue(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &TenantScope,
    project: Uuid,
    kind: &str,
    key: String,
    run: Uuid,
) -> DbResult<Uuid> {
    let job_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO jobs (id, tenant_id, project_id, actor_id, kind, idempotency_key, payload, max_attempts)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 3)",
    )
    .bind(job_id)
    .bind(scope.tenant_id.as_uuid())
    .bind(project)
    .bind(scope.actor.as_uuid())
    .bind(kind)
    .bind(key)
    .bind(serde_json::json!({ "ai_run_id": run }))
    .execute(&mut **tx)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(job_id)
}

/// Copilot use for one provider and model (EN-4.4). Runs in projects the
/// reader cannot see are not counted.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AiUsage {
    /// The workspace's named provider at the time; `None` = the deployment default.
    pub provider: Option<String>,
    /// As the model service reported it; `None` for runs that never reached a model.
    pub model: Option<String>,
    pub runs: i64,
    pub failed_runs: i64,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub avg_latency_ms: i64,
}

impl Db {
    pub async fn ai_policy(&self, scope: &TenantScope) -> DbResult<AiPolicy> {
        let mut tx = self.tenant_tx(scope).await?;
        let p = sqlx::query_as::<_, AiPolicy>(
            "SELECT enabled, allow_sample_values, runs_per_day, provider FROM tenant_ai_policy WHERE tenant_id = $1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(p.unwrap_or_default())
    }

    pub async fn set_ai_policy(&self, scope: &TenantScope, p: &AiPolicy) -> DbResult<AiPolicy> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "INSERT INTO tenant_ai_policy (tenant_id, enabled, allow_sample_values, runs_per_day, updated_by, provider)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (tenant_id) DO UPDATE SET enabled = EXCLUDED.enabled,
                 allow_sample_values = EXCLUDED.allow_sample_values, runs_per_day = EXCLUDED.runs_per_day,
                 provider = EXCLUDED.provider,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(p.enabled)
        .bind(p.allow_sample_values)
        .bind(p.runs_per_day)
        .bind(scope.actor.as_uuid())
        .bind(p.provider.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("ai_policy.update", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::to_value(p).unwrap_or_default());
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.ai_policy(scope).await
    }

    /// EN-4.4: copilot use over the last `days` days, per provider and model.
    pub async fn ai_usage(&self, scope: &TenantScope, days: i32) -> DbResult<Vec<AiUsage>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as::<_, AiUsage>(
            "SELECT r.provider, s.model,
                    count(DISTINCT r.id) AS runs,
                    count(DISTINCT r.id) FILTER (WHERE r.status = 'failed') AS failed_runs,
                    count(s.id) AS calls,
                    coalesce(sum(s.input_tokens), 0)::bigint AS input_tokens,
                    coalesce(sum(s.output_tokens), 0)::bigint AS output_tokens,
                    coalesce(avg(s.latency_ms), 0)::bigint AS avg_latency_ms
               FROM ai_runs r
               LEFT JOIN ai_steps s ON s.tenant_id = r.tenant_id AND s.run_id = r.id AND s.kind = 'llm'
              WHERE r.tenant_id = $1 AND r.created_at >= now() - make_interval(days => $2)
              GROUP BY r.provider, s.model
              ORDER BY runs DESC, s.model",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(days.clamp(1, 366))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    pub async fn ai_runs_today(&self, scope: &TenantScope) -> DbResult<i64> {
        let mut tx = self.tenant_tx(scope).await?;
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM ai_runs WHERE tenant_id = $1
               AND created_at >= date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(n)
    }

    /// Record a question and queue its planning job, atomically.
    pub async fn create_ai_run(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        question: &str,
    ) -> DbResult<AiRun> {
        let q = question.trim();
        if q.is_empty() || q.chars().count() > 2000 {
            return Err(DbError::Invalid(
                "the question must be 1-2000 characters".into(),
            ));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let id = Uuid::now_v7();
        let job = enqueue(
            &mut tx,
            scope,
            project.as_uuid(),
            AI_PLAN_JOB,
            format!("ai-plan:{id}"),
            id,
        )
        .await?;
        sqlx::query(
            "INSERT INTO ai_runs (id, tenant_id, project_id, actor_id, question, status, job_id, provider)
             VALUES ($1, $2, $3, $4, $5, 'planning', $6, (SELECT provider FROM tenant_ai_policy WHERE tenant_id = $2))",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(q)
        .bind(job)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("ai.ask", "ai_run", id)
            .with_metadata(serde_json::json!({ "project_id": project.as_uuid(), "question_chars": q.chars().count() }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_ai_run(scope, id).await
    }

    pub async fn get_ai_run(&self, scope: &TenantScope, id: Uuid) -> DbResult<AiRun> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query_as::<_, AiRun>(
            "SELECT r.id, r.tenant_id, r.project_id, r.actor_id, r.question, r.category, r.plan, r.sql_text,
                    r.query_run_id, r.answer, r.error_message, r.job_id, r.stats_run_id, r.provider, r.draft, r.created_at, r.updated_at,
                    CASE WHEN r.status IN ('planning', 'executing') AND j.status = 'cancelled' THEN 'cancelled'
                         WHEN r.status IN ('planning', 'executing') AND j.status = 'failed' THEN 'failed'
                         ELSE r.status END AS status
             FROM ai_runs r LEFT JOIN jobs j ON j.tenant_id = r.tenant_id AND j.id = r.job_id
             WHERE r.tenant_id = $1 AND r.id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        r.ok_or(DbError::NotFound)
    }

    pub async fn list_ai_runs(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        limit: i64,
    ) -> DbResult<Vec<AiRun>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, AiRun>(
            "SELECT * FROM ai_runs WHERE tenant_id = $1 AND project_id = $2 ORDER BY created_at DESC LIMIT $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(limit.clamp(1, 100))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Planning finished: the plan waits for the researcher's approval.
    pub async fn set_ai_plan(
        &self,
        scope: &TenantScope,
        id: Uuid,
        category: &str,
        plan: &serde_json::Value,
        sql: &str,
    ) -> DbResult<()> {
        self.ai_update(
            scope,
            "UPDATE ai_runs SET status = 'awaiting_approval', category = $3, plan = $4, sql_text = $5, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status = 'planning'",
            id,
            Some(AuditEvent::success("ai.plan", "ai_run", id).with_metadata(serde_json::json!({
                "category": category, "sql_bytes": sql.len(), "analysis": plan["analysis"]["type"],
            }))),
            |q| q.bind(category).bind(plan).bind(sql),
        )
        .await
    }

    pub async fn fail_ai_run(&self, scope: &TenantScope, id: Uuid, message: &str) -> DbResult<()> {
        let m: String = message.chars().take(1000).collect();
        self.ai_update(
            scope,
            "UPDATE ai_runs SET status = 'failed', error_message = $3, draft = NULL, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status IN ('planning', 'executing')",
            id,
            Some(AuditEvent::failure("ai.run", "ai_run", id)
                .with_metadata(serde_json::json!({ "message": m.chars().take(200).collect::<String>() }))),
            |q| q.bind(m),
        )
        .await
    }

    /// The researcher approves (optionally with edited SQL, already
    /// validated by the caller): queue execution.
    pub async fn approve_ai_run(
        &self,
        scope: &TenantScope,
        id: Uuid,
        sql: &str,
    ) -> DbResult<AiRun> {
        self.approve_ai_run_with(scope, id, sql, false).await
    }

    /// Approve, optionally without the plan's proposed analysis: it is
    /// removed from the plan, so it never runs (TD-035).
    pub async fn approve_ai_run_with(
        &self,
        scope: &TenantScope,
        id: Uuid,
        sql: &str,
        skip_analysis: bool,
    ) -> DbResult<AiRun> {
        let run = self.get_ai_run(scope, id).await?;
        if run.status != "awaiting_approval" {
            return Err(DbError::Conflict(format!(
                "cannot be approved (status {})",
                run.status
            )));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let job = enqueue(
            &mut tx,
            scope,
            run.project_id,
            AI_EXECUTE_JOB,
            format!("ai-exec:{id}"),
            id,
        )
        .await?;
        let n = sqlx::query(
            "UPDATE ai_runs SET status = 'executing', sql_text = $3, job_id = $4, updated_at = now(),
                 plan = CASE WHEN $5 THEN plan - 'analysis' ELSE plan END
             WHERE tenant_id = $1 AND id = $2 AND status = 'awaiting_approval'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(sql)
        .bind(job)
        .bind(skip_analysis)
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::Conflict("changed concurrently".into()));
        }
        let edited = run.sql_text.as_deref() != Some(sql);
        let ev = AuditEvent::success("ai.approve", "ai_run", id)
            .with_metadata(serde_json::json!({
                "sql_edited": edited,
                "analysis_skipped": skip_analysis && run.plan.as_ref().is_some_and(|p| p["analysis"].is_object()),
            }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_ai_run(scope, id).await
    }

    pub async fn reject_ai_run(&self, scope: &TenantScope, id: Uuid) -> DbResult<AiRun> {
        // Not found (another tenant's or no such run) before "not awaiting
        // approval": the answer must not suggest that a hidden run exists.
        self.get_ai_run(scope, id).await?;
        self.ai_update(
            scope,
            "UPDATE ai_runs SET status = 'rejected', updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status = 'awaiting_approval'",
            id,
            Some(AuditEvent::success("ai.reject", "ai_run", id)),
            |q| q,
        )
        .await
        .map_err(|e| match e {
            DbError::NotFound => {
                DbError::Conflict("can only reject a plan awaiting approval".into())
            }
            other => other,
        })?;
        self.get_ai_run(scope, id).await
    }

    pub async fn set_ai_query_run(
        &self,
        scope: &TenantScope,
        id: Uuid,
        query_run: Uuid,
    ) -> DbResult<()> {
        self.ai_update(
            scope,
            "UPDATE ai_runs SET query_run_id = $3, updated_at = now() WHERE tenant_id = $1 AND id = $2",
            id,
            None,
            |q| q.bind(query_run),
        )
        .await
    }

    /// Keep evidence E1 and the analysis's statistics run while the
    /// interpretation waits for it, and queue the interpretation.
    pub async fn set_ai_draft(
        &self,
        scope: &TenantScope,
        id: Uuid,
        project: rdl_core::ProjectId,
        stats_run: Uuid,
        draft: &serde_json::Value,
    ) -> DbResult<()> {
        self.ai_update(
            scope,
            "UPDATE ai_runs SET stats_run_id = $3, draft = $4, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status = 'executing'",
            id,
            None,
            |q| q.bind(stats_run).bind(draft),
        )
        .await?;
        self.enqueue_job(
            scope,
            crate::NewJob {
                kind: AI_INTERPRET_JOB.into(),
                idempotency_key: format!("{AI_INTERPRET_JOB}:{id}"),
                project_id: Some(project),
                payload: serde_json::json!({ "ai_run_id": id }),
                // Retries are the wait for the statistics run: about 40 minutes with backoff.
                max_attempts: 12,
            },
        )
        .await
        .map(|_| ())
    }

    pub async fn set_ai_answer(
        &self,
        scope: &TenantScope,
        id: Uuid,
        answer: &serde_json::Value,
    ) -> DbResult<()> {
        self.ai_update(
            scope,
            "UPDATE ai_runs SET status = 'succeeded', answer = $3, draft = NULL, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status = 'executing'",
            id,
            Some(AuditEvent::success("ai.answer", "ai_run", id).with_metadata(serde_json::json!({
                "verified": answer["verified"], "unverified_claims": answer["unverified_claims"],
                "evidence": answer["evidence"].as_array().map(|a| a.iter().map(|e| e["id"].clone()).collect::<Vec<_>>()),
            }))),
            |q| q.bind(answer),
        )
        .await
    }

    async fn ai_update<'q>(
        &self,
        scope: &TenantScope,
        sql: &'static str,
        id: Uuid,
        ev: Option<AuditEvent>,
        bind: impl FnOnce(
            sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
        )
            -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = bind(sqlx::query(sql).bind(scope.tenant_id.as_uuid()).bind(id))
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx)?;
        if n.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        // The outcome is audited in the same transaction as the change (US-10.2).
        if let Some(ev) = ev {
            audit::record(
                &mut tx,
                scope.tenant_id.as_uuid(),
                scope.actor.as_uuid(),
                &ev,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Append a step to a run's trace.
    pub async fn record_ai_step(
        &self,
        scope: &TenantScope,
        run: Uuid,
        s: &NewAiStep<'_>,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "INSERT INTO ai_steps (id, tenant_id, run_id, seq, kind, name, ok, model, input_tokens, output_tokens,
                                   latency_ms, prompt_sha256, detail)
             VALUES ($1, $2, $3,
                     (SELECT coalesce(max(seq), 0) + 1 FROM ai_steps WHERE tenant_id = $2 AND run_id = $3),
                     $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(run)
        .bind(s.kind)
        .bind(s.name)
        .bind(s.ok)
        .bind(s.model)
        .bind(s.input_tokens)
        .bind(s.output_tokens)
        .bind(s.latency_ms)
        .bind(s.prompt_sha256)
        .bind(&s.detail)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn list_ai_steps(&self, scope: &TenantScope, run: Uuid) -> DbResult<Vec<AiStep>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, AiStep>(
            "SELECT seq, kind, name, ok, model, input_tokens, output_tokens, latency_ms, prompt_sha256, detail, created_at
             FROM ai_steps WHERE tenant_id = $1 AND run_id = $2 ORDER BY seq",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(run)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}
