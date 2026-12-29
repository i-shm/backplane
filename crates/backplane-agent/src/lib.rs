//! Backplane node agent library: platform discovery, heartbeat construction, and run loop.

pub mod client;
pub mod config;
pub mod error;
pub mod report;

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use backplane_domain::AgentHeartbeat;
use backplane_platform::{HostPlatform, detect_platform_with_socket};
use chrono::Utc;

use crate::client::HeartbeatClient;
use crate::config::{AgentConfig, MAX_BACKOFF_SECS};
use crate::error::AgentError;
use crate::report::{HeartbeatContext, build_heartbeat, next_backoff};

/// Constructs the runtime [`HostPlatform`] for the current host, honoring any socket override.
#[must_use]
pub fn build_platform(config: &AgentConfig) -> Arc<dyn HostPlatform> {
    detect_platform_with_socket(config.podman_socket.clone())
}

/// Probes host facts and container runtime state once and delivers one heartbeat.
///
/// # Errors
/// Returns [`AgentError`] if host probing, container discovery, or HTTP delivery fails.
pub async fn collect_and_send_once(
    platform: &dyn HostPlatform,
    client: &HeartbeatClient,
    config: &AgentConfig,
) -> Result<AgentHeartbeat, AgentError> {
    let facts = platform.probe()?;
    let runtime = platform.runtime();
    let runtime_version = runtime.version().await?;
    let containers = runtime.list_containers().await?;

    let ctx = HeartbeatContext {
        node_id: config.node_id,
        node_name: &config.node_name,
        agent_version: env!("CARGO_PKG_VERSION"),
        sent_at: Utc::now(),
    };

    let heartbeat = build_heartbeat(
        ctx,
        &facts,
        platform.capabilities(),
        Some(&runtime_version),
        &containers,
    );

    client.send_heartbeat(&heartbeat).await?;
    Ok(heartbeat)
}

/// Runs the agent heartbeat loop until `shutdown` completes (or once if `config.once` is set).
///
/// Failed attempts in daemon mode retry with exponential backoff capped at 60 seconds.
/// In `--once` mode any error is returned immediately so the CLI exits non-zero.
///
/// # Errors
/// Returns [`AgentError`] on configuration errors, client construction errors, or failure in `--once` mode.
pub async fn run_agent<F>(
    platform: Arc<dyn HostPlatform>,
    config: AgentConfig,
    client: HeartbeatClient,
    shutdown: F,
) -> Result<(), AgentError>
where
    F: Future<Output = ()>,
{
    config.validate()?;

    if config.once {
        let heartbeat = collect_and_send_once(platform.as_ref(), &client, &config).await?;
        tracing::info!(
            node_id = %heartbeat.node_id,
            node_name = %heartbeat.node.name,
            instances = heartbeat.instances.len(),
            "heartbeat delivered (--once)"
        );
        return Ok(());
    }

    tokio::pin!(shutdown);
    let interval = Duration::from_secs(config.interval_secs);
    let mut consecutive_failures: u32 = 0;

    loop {
        let sleep_duration = match collect_and_send_once(platform.as_ref(), &client, &config).await
        {
            Ok(heartbeat) => {
                consecutive_failures = 0;
                tracing::info!(
                    node_id = %heartbeat.node_id,
                    node_name = %heartbeat.node.name,
                    instances = heartbeat.instances.len(),
                    "heartbeat delivered"
                );
                interval
            }
            Err(err) => {
                let delay = next_backoff(consecutive_failures, 1, MAX_BACKOFF_SECS);
                consecutive_failures = consecutive_failures.saturating_add(1);
                tracing::warn!(
                    node_id = %config.node_id,
                    retryable = err.is_retryable(),
                    retry_in_secs = delay.as_secs(),
                    error = %err,
                    "heartbeat attempt failed"
                );
                delay
            }
        };

        tokio::select! {
            () = &mut shutdown => {
                tracing::info!("agent shutdown signal received");
                break;
            }
            () = tokio::time::sleep(sleep_duration) => {}
        }
    }

    Ok(())
}
