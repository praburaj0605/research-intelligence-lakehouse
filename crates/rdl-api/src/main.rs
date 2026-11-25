use rdl_api::{AppState, app, config::Settings};
use rdl_db::{Db, MIGRATOR};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let settings = Settings::load()?;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info"));
    if settings.log_json {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    if settings.run_migrations {
        let url = settings.migrate_database_url.as_deref().ok_or_else(|| {
            anyhow::anyhow!("RDL_RUN_MIGRATIONS=true requires RDL_MIGRATE_DATABASE_URL")
        })?;
        let owner = Db::connect(url, 1).await?;
        MIGRATOR.run(owner.pool()).await?;
        owner.pool().close().await;
    }
    let db = Db::connect(&settings.database_url, settings.db_max_connections).await?;
    db.assert_rls_enforced().await?;
    let listener = tokio::net::TcpListener::bind(&settings.bind_addr).await?;
    tracing::info!(addr = %settings.bind_addr, "rdl-api listening");
    tracing::info!(env = ?settings.env, auth_mode = ?settings.auth.mode, "configuration loaded");
    let state = AppState::new(db, settings)?;
    axum::serve(listener, app(state))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutting down");
}
