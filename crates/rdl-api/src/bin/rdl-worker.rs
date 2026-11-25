//! Background worker: claims jobs from the Postgres queue and runs them.
//! Shares the API's configuration (`RDL_*`). `RDL_DATABASE_URL` must use a
//! login role that is a member of BOTH `rdl_worker` and `rdl_app`.

use rdl_api::config::Settings;
use rdl_db::Db;
use rdl_jobs::{Worker, WorkerConfig};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let settings = Settings::load()?;
    let _telemetry = rdl_api::telemetry::init(settings.log_json, settings.otel_enabled)?;
    let db = Db::connect(&settings.database_url, settings.db_max_connections).await?;
    db.assert_rls_enforced().await?;
    let storage = settings.storage.build()?;
    let id = format!(
        "{}-{}",
        std::env::var("HOSTNAME").unwrap_or_else(|_| "worker".into()),
        uuid::Uuid::now_v7().simple()
    );
    let mut worker = Worker::new(db, WorkerConfig::new(id.clone()));
    let scanner = settings.scanner.build()?;
    tracing::info!(scanner = scanner.name(), "malware scanning");
    rdl_ingest::register(&mut worker, storage, scanner);
    tracing::info!(worker = %id, "rdl-worker started");
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("shutdown requested; finishing the current job");
        let _ = tx.send(true);
    });
    worker.run(rx).await;
    Ok(())
}
