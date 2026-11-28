//! `rdl-agent --config /etc/rdl-agent/agent.json` — see `docs/connectors/agent.md`.

use rdl_agent::{Agent, Config, Polled, VERSION};
use std::path::PathBuf;
use std::time::Instant;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .json()
        .init();
    let mut args = std::env::args().skip(1);
    let path = match (args.next().as_deref(), args.next()) {
        (Some("--config"), Some(p)) => PathBuf::from(p),
        (Some("--version"), None) => {
            println!("rdl-agent {VERSION}");
            return Ok(());
        }
        (None, None) => PathBuf::from(
            std::env::var("RDL_AGENT_CONFIG")
                .unwrap_or_else(|_| "/etc/rdl-agent/agent.json".into()),
        ),
        _ => anyhow::bail!("usage: rdl-agent [--config FILE] | --version"),
    };
    let agent = Agent::new(&Config::load(&path)?)?;
    tracing::info!(version = VERSION, "rdl-agent started");
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut last_report: Option<Instant> = None;
    let mut failures = 0u32;
    loop {
        if last_report.is_none_or(|t| t.elapsed() >= agent.report_every) {
            match agent.report().await {
                Ok(r) => {
                    tracing::info!(sources = r.matched.len(), "tables reported");
                    last_report = Some(Instant::now());
                }
                Err(e) => tracing::warn!(error = %format!("{e:#}"), "could not report tables"),
            }
        }
        let wait = match agent.poll_once().await {
            Ok(Polled::Idle) => {
                failures = 0;
                agent.poll
            }
            // More work may be waiting.
            Ok(_) => {
                failures = 0;
                std::time::Duration::ZERO
            }
            Err(e) => {
                failures = (failures + 1).min(6);
                tracing::warn!(error = %format!("{e:#}"), "could not reach the platform");
                agent.poll * 2u32.pow(failures)
            }
        };
        #[cfg(unix)]
        let stop = async {
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} }
        };
        #[cfg(not(unix))]
        let stop = tokio::signal::ctrl_c();
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = stop => {
                tracing::info!("stopping");
                return Ok(());
            }
        }
    }
}
