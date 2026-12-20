use rdl_api::{AppState, app, config::Settings};
use rdl_db::{Db, MIGRATOR};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut settings = Settings::load()?;
    settings.resolve_wrapped_keys().await?;
    let _telemetry = rdl_api::telemetry::init(settings.log_json, settings.otel_enabled)?;
    // `rdl-api migrate`: apply migrations and exit (Kubernetes migration Job).
    // `rdl-api platform-owner <email>`: grant the first platform owner (S3) with
    // the database owner's connection, then exit. The person must have signed in once.
    if std::env::args().nth(1).as_deref() == Some("platform-owner") {
        let email = std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("usage: rdl-api platform-owner <email>"))?;
        let url = settings.migrate_database_url.as_deref().ok_or_else(|| {
            anyhow::anyhow!("platform-owner needs RDL_MIGRATE_DATABASE_URL (the database owner)")
        })?;
        let owner = Db::connect(url, 1).await?;
        if !owner.grant_platform_owner_by_email(&email).await? {
            anyhow::bail!(
                "nobody with that email has signed in yet; sign in once, then run this again"
            );
        }
        tracing::info!("platform owner granted");
        return Ok(());
    }
    let migrate_only = std::env::args().nth(1).as_deref() == Some("migrate");

    if settings.run_migrations || migrate_only {
        let url = settings.migrate_database_url.as_deref().ok_or_else(|| {
            anyhow::anyhow!("RDL_RUN_MIGRATIONS=true requires RDL_MIGRATE_DATABASE_URL")
        })?;
        let owner = Db::connect(url, 1).await?;
        MIGRATOR.run(owner.pool()).await?;
        owner.pool().close().await;
        if migrate_only {
            tracing::info!("migrations applied");
            return Ok(());
        }
    }
    let db = Db::connect(&settings.database_url, settings.db_max_connections).await?;
    db.assert_rls_enforced().await?;
    let listener = tokio::net::TcpListener::bind(&settings.bind_addr).await?;
    tracing::info!(addr = %settings.bind_addr, "rdl-api listening");
    tracing::info!(env = ?settings.env, auth_mode = ?settings.auth.mode, "configuration loaded");
    let lake = settings.lake.connect().await?;
    let state = AppState::new(db, settings)?.with_lake(lake);
    axum::serve(
        listener,
        app(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown())
    .await?;
    Ok(())
}

async fn shutdown() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutting down");
}
