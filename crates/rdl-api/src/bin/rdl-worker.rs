//! Background worker: claims jobs from the Postgres queue and runs them.
//! Shares the API's configuration (`RDL_*`). `RDL_DATABASE_URL` must use a
//! login role that is a member of BOTH `rdl_worker` and `rdl_app`.

use rdl_api::config::Settings;
use rdl_db::Db;
use rdl_jobs::{Worker, WorkerConfig};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut settings = Settings::load()?;
    settings.resolve_wrapped_keys().await?;
    let _telemetry = rdl_api::telemetry::init(settings.log_json, settings.otel_enabled)?;
    let db = Db::connect(&settings.database_url, settings.db_max_connections).await?;
    db.assert_rls_enforced().await?;
    let storage = settings.storage.build()?;
    let id = format!(
        "{}-{}",
        std::env::var("HOSTNAME").unwrap_or_else(|_| "worker".into()),
        uuid::Uuid::now_v7().simple()
    );
    let mut worker = Worker::new(db.clone(), WorkerConfig::new(id.clone()));
    // M5: the statistics engine container runs `stats.run` jobs only.
    if settings.stats.dedicated {
        let lake =
            settings.lake.connect().await?.ok_or_else(|| {
                anyhow::anyhow!("statistical runs need the lake (RDL_LAKE__CATALOG)")
            })?;
        rdl_stats::register(
            &mut worker,
            storage,
            lake,
            settings.stats.clone(),
            settings.query.job_limits(),
        );
        tracing::info!(worker = %id, python = %settings.stats.python, "rdl-worker started (statistics only)");
        return run(worker).await;
    }
    let scanner = settings.scanner.build()?;
    // KI-017: close abandoned uploads every 15 minutes.
    {
        let (db, storage) = (db.clone(), storage.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(15 * 60));
            loop {
                tick.tick().await;
                match rdl_ingest::maintenance::expire_uploads(&db, &storage).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(sessions = n, "closed abandoned uploads"),
                    Err(e) => tracing::warn!(error = %e, "upload expiry failed"),
                }
            }
        });
    }
    tracing::info!(scanner = scanner.name(), "malware scanning");
    // US-6.2: silver Iceberg tables when a lake is configured (TD-019).
    let lake = settings.lake.connect().await?;
    match &lake {
        Some(_) => tracing::info!(lake = ?settings.lake, "lake tables enabled"),
        None => tracing::info!("lake disabled: ingestion stops at bronze"),
    }
    rdl_ingest::register_with(
        &mut worker,
        storage.clone(),
        scanner,
        rdl_ingest::IngestOptions {
            tables: lake.is_some(),
        },
    );
    // US-2.2 (TD-066): invitation emails, when an SMTP server is configured.
    if let Some(mailer) = rdl_api::email::Mailer::from_settings(&settings.email)? {
        rdl_api::email::register(&mut worker, mailer);
        tracing::info!("invitation emails enabled");
    }
    // EN-1.1/1.2 (TD-051): database imports, and scheduled refreshes every 5 minutes.
    if settings.connectors.enabled {
        rdl_ingest::connectors::job::register(
            &mut worker,
            storage.clone(),
            settings.connectors.import_settings()?,
        );
        rdl_ingest::connectors::job::register_agent_finish(&mut worker, storage.clone());
        let db = db.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(5 * 60));
            loop {
                tick.tick().await;
                match rdl_ingest::connectors::job::enqueue_due(&db).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(imports = n, "queued scheduled imports"),
                    Err(e) => tracing::warn!(error = %e, "scheduled imports failed"),
                }
                // EN-1.4: exports no agent finished.
                match db.expire_agent_tasks().await {
                    Ok(0) => {}
                    Ok(n) => tracing::warn!(tasks = n, "agent exports expired"),
                    Err(e) => tracing::warn!(error = %e, "expiring agent exports failed"),
                }
            }
        });
        tracing::info!("database imports enabled");
    }
    // AM-2.4: time-boxed access ends on schedule (every minute; the API also
    // refuses expired members at once, this removes the rows and audits it).
    {
        let db = db.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                tick.tick().await;
                match db.expire_memberships().await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(members = n, "expired time-boxed memberships"),
                    Err(e) => tracing::warn!(error = %e, "membership expiry failed"),
                }
            }
        });
    }
    // US-10.3: project erasure, and a daily retention sweep.
    rdl_lake::retention::register(&mut worker, storage.clone(), lake.clone());
    {
        let db = db.clone();
        let (erase_storage, erase_lake) = (storage.clone(), lake.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(6 * 60 * 60));
            loop {
                tick.tick().await;
                match rdl_lake::retention::sweep(&db).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(
                        projects = n,
                        "retention: queued deletion of archived projects"
                    ),
                    Err(e) => tracing::warn!(error = %e, "retention sweep failed"),
                }
                match rdl_lake::retention::erase_due_tenants(&db, &erase_storage, &erase_lake).await
                {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(
                        organisations = n,
                        "erased organisations past their grace period"
                    ),
                    Err(e) => tracing::warn!(error = %e, "organisation erasure failed"),
                }
            }
        });
    }
    if let Some(lake) = lake {
        rdl_lake::job::register(&mut worker, storage.clone(), lake.clone());
        // US-5.4: column meanings and join suggestions.
        rdl_lake::suggest::register(&mut worker, lake.clone());
        // US-10.3: project export archives.
        rdl_reports::export::register(
            &mut worker,
            storage.clone(),
            lake.clone(),
            settings.query.job_limits(),
        );
        // US-6.4: background query runs.
        rdl_lake::runs::register(
            &mut worker,
            storage,
            lake.clone(),
            settings.query.job_limits(),
        );
        // M4: AI copilot (needs a model provider and the lake).
        // US-10.6: the deployment's other named providers, chosen per tenant.
        let mut alternatives = std::collections::HashMap::new();
        for (name, p) in &settings.ai_providers {
            if let Some(llm) = p.build()? {
                tracing::info!(name = %name, provider = %llm.name(), "named AI provider available");
                alternatives.insert(name.clone(), llm);
            }
        }
        match settings.ai.build()? {
            Some(llm) => {
                tracing::info!(provider = %llm.name(), "AI copilot enabled");
                rdl_ai::copilot::register(
                    &mut worker,
                    rdl_ai::Copilot {
                        llm,
                        lake,
                        limits: rdl_ai::CopilotLimits::default(),
                        statistics: settings.stats.enabled,
                        alternatives: std::sync::Arc::new(alternatives),
                    },
                );
            }
            None => tracing::info!("AI copilot disabled (no provider configured)"),
        }
    }
    tracing::info!(worker = %id, "rdl-worker started");
    run(worker).await
}

async fn run(worker: Worker) -> anyhow::Result<()> {
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("shutdown requested; finishing the current job");
        let _ = tx.send(true);
    });
    worker.run(rx).await;
    Ok(())
}
