//! Background job runtime (JOB-1).
//!
//! A [`Worker`] claims jobs from the Postgres queue, **re-resolves the
//! enqueuing actor's membership** (so revoked access stops queued work), runs
//! the registered handler with a tenant-scoped [`JobContext`], heartbeats the
//! lease while it runs, and records success, retryable failure (with backoff),
//! terminal failure or cancellation. All state changes are fenced by the
//! worker's lease, so a stalled worker can never overwrite a job another
//! worker has taken over.

use opentelemetry::KeyValue;
use rdl_core::{TenantId, TenantScope, UserId};
use rdl_db::{Db, DbError, FailOutcome, Job};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tracing::Instrument;

/// Error returned by a handler.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct JobError {
    pub message: String,
    /// Retry (with backoff) while attempts remain.
    pub retryable: bool,
}

impl JobError {
    pub fn retryable(m: impl Into<String>) -> Self {
        Self {
            message: m.into(),
            retryable: true,
        }
    }
    pub fn permanent(m: impl Into<String>) -> Self {
        Self {
            message: m.into(),
            retryable: false,
        }
    }
}

/// What a handler gets: the job, a verified tenant scope for the enqueuing
/// actor, and the database. Tenant data must be accessed through
/// `ctx.db.tenant_tx(&ctx.scope)` or scoped repository functions.
#[derive(Clone)]
pub struct JobContext {
    pub job: Job,
    pub scope: TenantScope,
    pub db: Db,
    progress: watch::Sender<Option<f32>>,
}

impl JobContext {
    /// Report progress (0..=1); sent with the next heartbeat.
    pub fn set_progress(&self, p: f32) {
        let _ = self.progress.send(Some(p.clamp(0.0, 1.0)));
    }
}

type BoxFut = Pin<Box<dyn Future<Output = Result<serde_json::Value, JobError>> + Send>>;
type Handler = Arc<dyn Fn(JobContext) -> BoxFut + Send + Sync>;

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub id: String,
    pub lease: Duration,
    pub heartbeat: Duration,
    pub poll_interval: Duration,
}

impl WorkerConfig {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            lease: Duration::from_secs(60),
            heartbeat: Duration::from_secs(15),
            poll_interval: Duration::from_secs(2),
        }
    }
}

/// Outcome of processing one job (for tests and metrics).
#[derive(Debug, Clone, PartialEq)]
pub enum Processed {
    Succeeded,
    Retrying,
    Failed,
    Cancelled,
    /// Another worker took the job over (our lease expired); nothing recorded.
    LeaseLost,
}

pub struct Worker {
    db: Db,
    cfg: WorkerConfig,
    handlers: HashMap<String, Handler>,
}

impl Worker {
    /// `db` must connect as a role in both `rdl_worker` and `rdl_app`.
    pub fn new(db: Db, cfg: WorkerConfig) -> Self {
        Self {
            db,
            cfg,
            handlers: HashMap::new(),
        }
    }

    pub fn register<F, Fut>(&mut self, kind: &str, f: F)
    where
        F: Fn(JobContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, JobError>> + Send + 'static,
    {
        self.handlers
            .insert(kind.to_string(), Arc::new(move |ctx| Box::pin(f(ctx))));
    }

    fn kinds(&self) -> Vec<String> {
        let mut k: Vec<String> = self.handlers.keys().cloned().collect();
        k.sort();
        k
    }

    /// Claim and process at most one job. Returns `None` when the queue is empty.
    pub async fn run_once(&self) -> Result<Option<(Job, Processed)>, DbError> {
        let lease = self.cfg.lease.as_secs().max(1) as i64;
        let Some(job) = self
            .db
            .claim_job(&self.cfg.id, &self.kinds(), lease)
            .await?
        else {
            return Ok(None);
        };
        let span = tracing::info_span!("job", job.id = %job.id, job.kind = %job.kind, tenant = %job.tenant_id, attempt = job.attempts);
        // US-1.4: time from becoming runnable to being claimed.
        let wait = (chrono::Utc::now() - job.run_after)
            .to_std()
            .unwrap_or_default();
        metrics::queue_wait().record(
            wait.as_secs_f64(),
            &[KeyValue::new("job.kind", job.kind.clone())],
        );
        let started = std::time::Instant::now();
        let outcome = self.process(job.clone()).instrument(span.clone()).await?;
        metrics::duration().record(
            started.elapsed().as_secs_f64(),
            &[
                KeyValue::new("job.kind", job.kind.clone()),
                KeyValue::new("outcome", metrics::outcome(&outcome)),
            ],
        );
        span.in_scope(|| tracing::info!(?outcome, "job processed"));
        Ok(Some((job, outcome)))
    }

    async fn process(&self, job: Job) -> Result<Processed, DbError> {
        let owner = self.cfg.id.as_str();
        // US-2.4: act with the *current* rights of the enqueuing actor.
        let scope = match self
            .db
            .resolve_scope(UserId(job.actor_id), TenantId(job.tenant_id))
            .await?
        {
            Some(s) => s,
            // AM-1.9: the first-admin email is queued by the platform operator who
            // provisioned the organisation; it runs with read-only rights there.
            None if job.payload["platform"] == true
                && self.db.is_platform_actor(UserId(job.actor_id)).await? =>
            {
                rdl_core::TenantScope {
                    tenant_id: TenantId(job.tenant_id),
                    actor: UserId(job.actor_id),
                    role: rdl_core::Role::ReadOnly,
                }
            }
            None => {
                return self
                    .record_failure(
                        &job,
                        "the user who started this job no longer has access",
                        false,
                    )
                    .await;
            }
        };
        let Some(handler) = self.handlers.get(&job.kind).cloned() else {
            return self
                .record_failure(&job, "no handler registered for this job kind", false)
                .await;
        };
        let (ptx, mut prx) = watch::channel(None);
        let ctx = JobContext {
            job: job.clone(),
            scope,
            db: self.db.clone(),
            progress: ptx,
        };
        // The handler runs in its own task, inside the job's span.
        let mut work = tokio::spawn(handler(ctx).instrument(tracing::Span::current()));
        let lease = self.cfg.lease.as_secs().max(1) as i64;
        let mut ticker = tokio::time::interval(self.cfg.heartbeat);
        ticker.tick().await; // first tick fires immediately
        let result = loop {
            tokio::select! {
                r = &mut work => break r,
                _ = ticker.tick() => {
                    let progress = *prx.borrow_and_update();
                    match self.db.heartbeat_job(job.id, owner, lease, progress).await {
                        Ok(false) => {}
                        Ok(true) => {
                            work.abort();
                            return match self.db.mark_job_cancelled(job.id, owner).await {
                                Ok(()) => Ok(Processed::Cancelled),
                                Err(DbError::LeaseLost) => Ok(Processed::LeaseLost),
                                Err(e) => Err(e),
                            };
                        }
                        Err(DbError::LeaseLost) => {
                            work.abort();
                            return Ok(Processed::LeaseLost);
                        }
                        Err(e) => tracing::warn!(error = %e, "heartbeat failed; will retry"),
                    }
                }
            }
        };
        match result {
            Ok(Ok(value)) => match self.db.complete_job(job.id, owner, &value).await {
                Ok(()) => Ok(Processed::Succeeded),
                Err(DbError::LeaseLost) => Ok(Processed::LeaseLost),
                Err(e) => Err(e),
            },
            Ok(Err(e)) => self.record_failure(&job, &e.message, e.retryable).await,
            Err(join) if join.is_panic() => {
                self.record_failure(&job, "job handler panicked", true)
                    .await
            }
            Err(_) => Ok(Processed::LeaseLost),
        }
    }

    async fn record_failure(
        &self,
        job: &Job,
        msg: &str,
        retryable: bool,
    ) -> Result<Processed, DbError> {
        match self.db.fail_job(job, &self.cfg.id, msg, retryable).await {
            Ok(FailOutcome::Retrying { .. }) => Ok(Processed::Retrying),
            Ok(FailOutcome::Failed) => Ok(Processed::Failed),
            Err(DbError::LeaseLost) => Ok(Processed::LeaseLost),
            Err(e) => Err(e),
        }
    }

    /// Poll until `shutdown` flips to true. Finishes the current job first.
    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) {
        loop {
            if *shutdown.borrow() {
                break;
            }
            match self.run_once().await {
                Ok(Some(_)) => continue,
                Ok(None) => {}
                Err(e) => tracing::error!(error = %e, "worker poll failed"),
            }
            tokio::select! {
                _ = tokio::time::sleep(self.cfg.poll_interval) => {}
                _ = shutdown.changed() => {}
            }
        }
    }
}

/// Job metrics (US-1.4). Attributes are the job kind and outcome only: no
/// tenant, user or payload (bounded cardinality, nothing identifying).
/// Exported when the process configured an OpenTelemetry meter provider.
mod metrics {
    use super::Processed;
    use opentelemetry::metrics::Histogram;
    use std::sync::OnceLock;

    fn meter() -> opentelemetry::metrics::Meter {
        opentelemetry::global::meter("rdl-jobs")
    }

    pub fn duration() -> &'static Histogram<f64> {
        static H: OnceLock<Histogram<f64>> = OnceLock::new();
        H.get_or_init(|| {
            meter()
                .f64_histogram("rdl.job.duration")
                .with_unit("s")
                .with_description("Time to process one job attempt, by kind and outcome")
                .build()
        })
    }

    pub fn queue_wait() -> &'static Histogram<f64> {
        static H: OnceLock<Histogram<f64>> = OnceLock::new();
        H.get_or_init(|| {
            meter()
                .f64_histogram("rdl.job.queue_wait")
                .with_unit("s")
                .with_description(
                    "Time from a job becoming runnable to a worker claiming it, by kind",
                )
                .build()
        })
    }

    pub fn outcome(p: &Processed) -> &'static str {
        match p {
            Processed::Succeeded => "succeeded",
            Processed::Retrying => "retrying",
            Processed::Failed => "failed",
            Processed::Cancelled => "cancelled",
            Processed::LeaseLost => "lease_lost",
        }
    }
}
