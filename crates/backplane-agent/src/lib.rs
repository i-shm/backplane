//! Backplane node agent library: platform discovery, heartbeat construction, job execution, and run loop.

pub mod archive;
pub mod client;
pub mod config;
pub mod error;
pub mod jobs;
pub mod report;

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use backplane_domain::{AgentHeartbeat, HealthStatus, JobKind, JobResultStatus};
use backplane_platform::{ExecSpec, HostPlatform, detect_platform_with_socket};
use chrono::Utc;

use crate::client::HeartbeatClient;
use crate::config::{AgentConfig, MAX_BACKOFF_SECS};
use crate::error::AgentError;
use crate::jobs::execute_job;
use crate::report::{HeartbeatContext, build_heartbeat, next_backoff};

/// Outcome of a single heartbeat delivery and sequential job execution cycle.
#[derive(Debug, Clone)]
pub struct HeartbeatCycleReport {
    /// Heartbeat payload delivered to the control plane.
    pub heartbeat: AgentHeartbeat,
    /// Number of claimed jobs received and processed during this cycle.
    pub jobs_processed: usize,
    /// Pairs of `(job_id, error_message)` for jobs that failed execution (after reporting failure).
    pub failed_jobs: Vec<(String, String)>,
}

/// Constructs the runtime [`HostPlatform`] for the current host, honoring any socket override.
#[must_use]
pub fn build_platform(config: &AgentConfig) -> Arc<dyn HostPlatform> {
    detect_platform_with_socket(config.podman_socket.clone())
}

/// Probes host facts and container runtime state once, delivers one heartbeat, executes any
/// returned jobs sequentially, and posts each terminal job result back to the control plane.
///
/// # Errors
/// Returns [`AgentError`] if host probing, container discovery, heartbeat delivery, or job result
/// reporting fails. Individual job execution failures are reported to the control plane and
/// recorded in [`HeartbeatCycleReport::failed_jobs`].
pub async fn collect_and_send_once(
    platform: &dyn HostPlatform,
    client: &HeartbeatClient,
    config: &AgentConfig,
) -> Result<HeartbeatCycleReport, AgentError> {
    let mut version_cache = BTreeMap::new();
    collect_and_send_once_with_cache(platform, client, config, &mut version_cache).await
}

async fn collect_and_send_once_with_cache(
    platform: &dyn HostPlatform,
    client: &HeartbeatClient,
    config: &AgentConfig,
    version_cache: &mut BTreeMap<String, String>,
) -> Result<HeartbeatCycleReport, AgentError> {
    let facts = platform.probe()?;
    let runtime = platform.runtime();
    let runtime_version = runtime.version().await?;
    let mut containers = runtime.list_containers().await?;

    let live_ids: HashSet<String> = containers.iter().map(|c| c.id.clone()).collect();
    version_cache.retain(|cid, _| live_ids.contains(cid));

    // Best-effort inspect enrichment to populate image digest, image created timestamp,
    // and image/container version labels when list_containers() omits them.
    for container in &mut containers {
        if container.image_digest.is_some()
            && container.image_created_at.is_some()
            && container.version.is_some()
            && matches!(
                container.health,
                Some(HealthStatus::Healthy) | Some(HealthStatus::Unhealthy)
            )
        {
            continue;
        }
        match runtime.inspect_container(&container.id).await {
            Ok(inspected) => {
                if container.image_digest.is_none() {
                    container.image_digest = inspected.image_digest;
                }
                if container.image_created_at.is_none() {
                    container.image_created_at = inspected.image_created_at;
                }
                if container.version.is_none() {
                    container.version = inspected.version;
                }
                if !matches!(
                    container.health,
                    Some(HealthStatus::Healthy) | Some(HealthStatus::Unhealthy)
                ) {
                    container.health = inspected.health;
                }
                for (key, value) in inspected.labels {
                    container.labels.entry(key).or_insert(value);
                }
            }
            Err(err) => {
                tracing::debug!(
                    container = %container.name,
                    error = %err,
                    "skipping runtime metadata inspect enrichment for container"
                );
            }
        }
        if container.version.is_none() {
            container.version = version_cache.get(&container.id).cloned();
        }
        let expected_instance_id = container
            .labels
            .get(backplane_domain::LABEL_INSTANCE_ID)
            .map(String::as_str)
            .unwrap_or("");
        if container.version.is_none()
            && container.state.eq_ignore_ascii_case("running")
            && !expected_instance_id.is_empty()
        {
            let spec = ExecSpec {
                cmd: vec![
                    "/opt/hermes/.venv/bin/python".to_owned(),
                    "-c".to_owned(),
                    "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())".to_owned(),
                    "--version".to_owned(),
                ],
                user: Some("hermes".to_owned()),
                stdin: None,
            };
            if let Ok(output) = runtime
                .exec_in_container(&container.id, expected_instance_id, &spec)
                .await
            {
                if output.exit_code == 0 {
                    if let Some(version) = crate::jobs::parse_hermes_version_output(&output.stdout)
                    {
                        version_cache.insert(container.id.clone(), version.clone());
                        container.version = Some(version);
                    }
                }
            }
        }
    }

    let ctx = HeartbeatContext {
        node_id: config.node_id,
        node_name: &config.node_name,
        agent_version: env!("CARGO_PKG_VERSION"),
        sent_at: Utc::now(),
    };

    let mut heartbeat = build_heartbeat(
        ctx,
        &facts,
        platform.capabilities(),
        Some(&runtime_version),
        &containers,
    );
    heartbeat.metrics = platform.sample_metrics();

    let ack = client.send_heartbeat(&heartbeat).await?;
    let jobs_processed = ack.jobs.len();
    let mut failed_jobs = Vec::new();

    for job in &ack.jobs {
        tracing::info!(
            job_id = %job.id,
            kind = %job.kind,
            instance_id = ?job.instance_id,
            "executing claimed lifecycle job"
        );

        let result = execute_job(runtime.as_ref(), config, job).await;
        if result.status == JobResultStatus::Failed {
            let reason = result
                .error
                .clone()
                .unwrap_or_else(|| "job failed".to_owned());
            tracing::warn!(
                job_id = %job.id,
                kind = %job.kind,
                error = %reason,
                "lifecycle job execution failed; reporting failure to control plane"
            );
            failed_jobs.push((job.id.clone(), reason));
        } else {
            if matches!(
                job.kind,
                JobKind::CreateInstance | JobKind::StartInstance | JobKind::UpdateInstance
            ) {
                cache_probed_version(version_cache, result.result.as_ref());
            }
            tracing::info!(
                job_id = %job.id,
                kind = %job.kind,
                "lifecycle job succeeded; reporting completion to control plane"
            );
        }

        client.post_job_result(&job.id, &result).await?;
    }

    Ok(HeartbeatCycleReport {
        heartbeat,
        jobs_processed,
        failed_jobs,
    })
}

fn cache_probed_version(
    version_cache: &mut BTreeMap<String, String>,
    result: Option<&serde_json::Value>,
) {
    let Some(obj) = result.and_then(serde_json::Value::as_object) else {
        return;
    };
    let cid = obj
        .get("container_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ver = obj
        .get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let (Some(container_id), Some(version)) = (cid, ver) {
        version_cache.insert(container_id.to_owned(), version.to_owned());
    }
}

/// Runs the agent heartbeat and job loop until `shutdown` completes (or once if `config.once` is set).
///
/// - In daemon mode (`once == false`), transient heartbeat/reporting errors retry with exponential
///   backoff capped at 60 seconds; failed job executions are reported to the control plane and do
///   not crash or stall the heartbeat loop.
/// - In `--once` mode (`once == true`), the agent sends one heartbeat, executes and reports any
///   returned jobs, and exits non-zero (`Err`) if the heartbeat, job result POST, or any executed
///   job failed.
///
/// # Errors
/// Returns [`AgentError`] on configuration errors or any failure in `--once` mode.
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
        let report = collect_and_send_once(platform.as_ref(), &client, &config).await?;
        tracing::info!(
            node_id = %report.heartbeat.node_id,
            node_name = %report.heartbeat.node.name,
            instances = report.heartbeat.instances.len(),
            jobs_processed = report.jobs_processed,
            failed_jobs = report.failed_jobs.len(),
            "heartbeat cycle finished (--once)"
        );
        if let Some((job_id, reason)) = report.failed_jobs.into_iter().next() {
            return Err(AgentError::JobFailed { job_id, reason });
        }
        return Ok(());
    }

    tokio::pin!(shutdown);
    let interval = Duration::from_secs(config.interval_secs);
    let mut consecutive_failures: u32 = 0;
    let mut version_cache: BTreeMap<String, String> = BTreeMap::new();

    loop {
        let sleep_duration = match collect_and_send_once_with_cache(
            platform.as_ref(),
            &client,
            &config,
            &mut version_cache,
        )
        .await
        {
            Ok(report) => {
                consecutive_failures = 0;
                tracing::info!(
                    node_id = %report.heartbeat.node_id,
                    node_name = %report.heartbeat.node.name,
                    instances = report.heartbeat.instances.len(),
                    jobs_processed = report.jobs_processed,
                    failed_jobs = report.failed_jobs.len(),
                    "heartbeat cycle completed"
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
                    "heartbeat cycle failed"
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
