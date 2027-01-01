//! Backplane node agent binary entrypoint.

use std::process::ExitCode;

use backplane_agent::client::HeartbeatClient;
use backplane_agent::config::AgentConfig;
use backplane_agent::error::AgentError;
use backplane_agent::{build_platform, run_agent};
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    init_tracing();

    let config = AgentConfig::parse();
    if let Err(err) = run(config).await {
        tracing::error!(error = %err, "backplane-agent exited with error");
        eprintln!("backplane-agent error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

async fn run(mut config: AgentConfig) -> Result<(), AgentError> {
    config.apply_env_fallbacks();
    config.validate()?;
    let platform = build_platform(&config);
    let client = HeartbeatClient::from_config(&config)?;
    run_agent(platform, config, client, shutdown_signal()).await
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("backplane_agent=info,backplane_platform=info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "failed to listen for Ctrl+C");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                let _ = stream.recv().await;
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to register SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!("received SIGINT, stopping agent"),
        () = terminate => tracing::info!("received SIGTERM, stopping agent"),
    }
}
