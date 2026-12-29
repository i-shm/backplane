//! Typed lifecycle job validation, safe data directory resolution, post-start readiness checks,
//! rollback, and execution.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use backplane_domain::{
    AgentJob, CreateInstanceJobPayload, HERMES_GATEWAY_CMD, InstanceActionJobPayload, InstanceId,
    InstanceSpec, JobKind, JobResultRequest, JobResultStatus, LABEL_INSTANCE_ID, LABEL_MANAGED,
    LABEL_MANAGED_TRUE, LABEL_NODE_ID, LABEL_PROFILE, RemoveMode, UpdateInstanceJobPayload,
    validate_host_port, validate_instance_name,
};
use backplane_platform::{
    ContainerRuntime, CreateContainerSpec, PlatformError, remove_dir_all_under_root,
    verify_managed_labels,
};
use tokio::time::Instant;

use crate::archive::create_instance_archive;
use crate::config::AgentConfig;

const DEFAULT_READY_POLL_INTERVAL: Duration = Duration::from_secs(1);
const DEFAULT_READY_HTTP_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_NO_PORT_SETTLE_DURATION: Duration = Duration::from_secs(3);
const MIN_HTTP_PROBE_TIMEOUT: Duration = Duration::from_millis(100);

/// Timing parameters governing post-start container and HTTP readiness checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadinessOptions {
    /// Total deadline for the instance to become ready.
    pub timeout: Duration,
    /// Delay between consecutive readiness polls.
    pub poll_interval: Duration,
    /// Per-request HTTP timeout for `GET http://127.0.0.1:{host_port}/`.
    pub http_timeout: Duration,
    /// Container-state check window used when `host_port` is absent from legacy action payloads.
    pub no_port_settle_duration: Duration,
}

impl ReadinessOptions {
    /// Derives production [`ReadinessOptions`] from [`AgentConfig`].
    #[must_use]
    pub fn from_config(config: &AgentConfig) -> Self {
        let timeout = Duration::from_secs(config.ready_timeout_secs.max(1));
        Self {
            timeout,
            poll_interval: DEFAULT_READY_POLL_INTERVAL,
            http_timeout: DEFAULT_READY_HTTP_TIMEOUT,
            no_port_settle_duration: DEFAULT_NO_PORT_SETTLE_DURATION.min(timeout),
        }
    }
}

/// Returns the explicit container command vector for Backplane-managed Hermes instances.
#[must_use]
pub fn hermes_gateway_command() -> Vec<String> {
    HERMES_GATEWAY_CMD
        .iter()
        .map(|&arg| arg.to_owned())
        .collect()
}

/// Returns `true` when an HTTP status from `GET http://127.0.0.1:{host_port}/` indicates the
/// Hermes gateway is serving traffic (`< 500`, rejecting `5xx` including `502`/`503`/`504`).
#[must_use]
pub fn is_ready_http_status(status: reqwest::StatusCode) -> bool {
    status.as_u16() < 500
}

/// Resolves and safely creates an instance's persistent data directory strictly beneath `data_root`.
///
/// Rejects NUL bytes, `..` traversal components, absolute paths outside `data_root`, `data_root`
/// itself, and symlink escapes detected via post-creation canonicalization.
///
/// # Errors
/// Returns a descriptive error string when the requested path violates boundary rules or I/O fails.
pub fn resolve_instance_data_dir(
    data_root: &Path,
    instance_name: &str,
    requested: Option<&str>,
) -> Result<PathBuf, String> {
    validate_instance_name(instance_name).map_err(|err| err.to_string())?;

    if !data_root.is_absolute()
        || data_root
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "agent data_root '{}' must be an absolute path without '..' components",
            data_root.display()
        ));
    }

    let candidate = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        None => data_root.join(instance_name),
        Some(raw) => {
            if raw.contains('\0') {
                return Err("data_dir must not contain NUL bytes".to_owned());
            }
            let req_path = Path::new(raw);
            if req_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(format!(
                    "data_dir '{raw}' must not contain parent directory ('..') traversal"
                ));
            }
            if req_path.is_absolute() {
                if !req_path.starts_with(data_root) || req_path == data_root {
                    return Err(format!(
                        "data_dir '{raw}' must reside strictly inside configured data root '{}'",
                        data_root.display()
                    ));
                }
                req_path.to_path_buf()
            } else {
                data_root.join(req_path)
            }
        }
    };

    if !candidate.starts_with(data_root) || candidate == data_root {
        return Err(format!(
            "resolved data_dir '{}' escapes configured data root '{}'",
            candidate.display(),
            data_root.display()
        ));
    }

    fs::create_dir_all(data_root).map_err(|err| {
        format!(
            "failed to create configured data root '{}': {err}",
            data_root.display()
        )
    })?;
    fs::create_dir_all(&candidate).map_err(|err| {
        format!(
            "failed to create instance data directory '{}': {err}",
            candidate.display()
        )
    })?;

    let canonical_root = fs::canonicalize(data_root).map_err(|err| {
        format!(
            "failed to canonicalize data root '{}': {err}",
            data_root.display()
        )
    })?;
    let canonical_candidate = fs::canonicalize(&candidate).map_err(|err| {
        format!(
            "failed to canonicalize instance data directory '{}': {err}",
            candidate.display()
        )
    })?;

    if !canonical_candidate.starts_with(&canonical_root) || canonical_candidate == canonical_root {
        return Err(format!(
            "canonical instance data directory '{}' escapes data root '{}'",
            canonical_candidate.display(),
            canonical_root.display()
        ));
    }

    Ok(canonical_candidate)
}

/// Resolves an existing instance data directory strictly beneath `data_root` without creating it.
///
/// Returns `Ok(None)` when the directory does not exist. Rejects NUL bytes, `..` traversal,
/// symlinks, non-directories, `data_root` itself, and paths escaping `data_root`.
///
/// # Errors
/// Returns a descriptive error string if the path violates containment rules or cannot be inspected.
pub fn resolve_existing_instance_data_dir(
    data_root: &Path,
    instance_name: &str,
    requested: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    validate_instance_name(instance_name).map_err(|err| err.to_string())?;

    if !data_root.is_absolute()
        || data_root
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "agent data_root '{}' must be an absolute path without '..' components",
            data_root.display()
        ));
    }

    let candidate = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        None => data_root.join(instance_name),
        Some(raw) => {
            if raw.contains('\0') {
                return Err("data_dir must not contain NUL bytes".to_owned());
            }
            let req_path = Path::new(raw);
            if req_path
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(format!(
                    "data_dir '{raw}' must not contain parent directory ('..') traversal"
                ));
            }
            if req_path.is_absolute() {
                req_path.to_path_buf()
            } else {
                data_root.join(req_path)
            }
        }
    };

    let meta = match fs::symlink_metadata(&candidate) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(format!(
                "failed to inspect instance data directory '{}': {err}",
                candidate.display()
            ));
        }
    };

    if meta.file_type().is_symlink() {
        return Err(format!(
            "instance data directory '{}' must not be a symlink",
            candidate.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!(
            "instance data path '{}' is not a directory",
            candidate.display()
        ));
    }

    let canonical_root = match fs::canonicalize(data_root) {
        Ok(root) => root,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if !candidate.starts_with(data_root) || candidate == data_root {
                return Err(format!(
                    "instance data directory '{}' escapes data root '{}'",
                    candidate.display(),
                    data_root.display()
                ));
            }
            return Ok(None);
        }
        Err(err) => {
            return Err(format!(
                "failed to canonicalize data root '{}': {err}",
                data_root.display()
            ));
        }
    };

    let canonical_candidate = match fs::canonicalize(&candidate) {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(format!(
                "failed to canonicalize instance data directory '{}': {err}",
                candidate.display()
            ));
        }
    };

    if !canonical_candidate.starts_with(&canonical_root) || canonical_candidate == canonical_root {
        return Err(format!(
            "canonical instance data directory '{}' escapes data root '{}'",
            canonical_candidate.display(),
            canonical_root.display()
        ));
    }

    Ok(Some(canonical_candidate))
}

/// Executes a single typed [`AgentJob`] against `runtime` and produces a terminal [`JobResultRequest`].
///
/// Enforces node identity, typed payload validation, data-root containment, managed-label guards,
/// post-start readiness checks (with rollback on create failure), and never invokes a shell or
/// panics on bad payloads or runtime failures.
pub async fn execute_job(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
) -> JobResultRequest {
    let readiness = ReadinessOptions::from_config(config);
    execute_job_with_readiness(runtime, config, job, readiness).await
}

/// Executes a single typed [`AgentJob`] using explicit [`ReadinessOptions`].
pub async fn execute_job_with_readiness(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
    readiness: ReadinessOptions,
) -> JobResultRequest {
    if job.node_id != config.node_id {
        return failed_result(
            config.node_id,
            format!(
                "job '{}' targets node {} but this agent is node {}",
                job.id, job.node_id, config.node_id
            ),
        );
    }

    let outcome = match job.kind {
        JobKind::CreateInstance => execute_create_instance(runtime, config, job, readiness).await,
        JobKind::StartInstance => execute_start_instance(runtime, job, readiness).await,
        JobKind::StopInstance => execute_stop_instance(runtime, job).await,
        JobKind::RestartInstance => execute_restart_instance(runtime, job, readiness).await,
        JobKind::DeleteInstance => execute_delete_instance(runtime, config, job).await,
        JobKind::ArchiveInstance => execute_archive_instance(runtime, config, job).await,
        JobKind::ExportInstance => execute_export_instance(runtime, config, job).await,
        JobKind::UpdateInstance => execute_update_instance(runtime, config, job, readiness).await,
    };

    match outcome {
        Ok(result) => JobResultRequest {
            node_id: config.node_id,
            status: JobResultStatus::Succeeded,
            result: Some(result),
            error: None,
        },
        Err(error) => failed_result(config.node_id, error),
    }
}

fn failed_result(node_id: backplane_domain::NodeId, error: String) -> JobResultRequest {
    JobResultRequest {
        node_id,
        status: JobResultStatus::Failed,
        result: None,
        error: Some(error),
    }
}

async fn check_container_running(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
) -> Result<(), String> {
    let inspected = runtime
        .inspect_container(container_name)
        .await
        .map_err(|err| {
            format!("failed to inspect container '{container_name}' during readiness check: {err}")
        })?;

    if let Some(count @ 1..) = inspected.restart_count {
        return Err(format!(
            "container '{container_name}' restarted during readiness check (restart_count={count})"
        ));
    }

    if !inspected.state.eq_ignore_ascii_case("running") {
        return Err(format!(
            "container '{container_name}' is not running during readiness check (state='{}')",
            inspected.state
        ));
    }

    Ok(())
}

async fn wait_for_instance_ready(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    host_port: Option<u16>,
    options: ReadinessOptions,
) -> Result<(), String> {
    let start = Instant::now();

    let Some(port) = host_port else {
        let settle_duration = options.no_port_settle_duration.min(options.timeout);
        let deadline = start + settle_duration;
        tracing::debug!(
            container = %container_name,
            settle_ms = settle_duration.as_millis(),
            "action payload omitted host_port; skipping HTTP probe and checking container state"
        );
        loop {
            check_container_running(runtime, container_name).await?;
            let now = Instant::now();
            if now >= deadline {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(now);
            tokio::time::sleep(options.poll_interval.min(remaining)).await;
        }
    };

    let http = reqwest::Client::builder()
        .timeout(options.http_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|err| format!("failed to construct readiness HTTP client: {err}"))?;

    let url = format!("http://127.0.0.1:{port}/");
    let deadline = start + options.timeout;
    let mut last_probe_error: Option<String>;

    loop {
        check_container_running(runtime, container_name).await?;

        let remaining_before_probe = deadline.saturating_duration_since(Instant::now());
        let min_probe = MIN_HTTP_PROBE_TIMEOUT.min(options.http_timeout);
        let attempt_timeout = if remaining_before_probe.is_zero() {
            min_probe
        } else {
            options
                .http_timeout
                .min(remaining_before_probe)
                .max(min_probe)
        };

        match http.get(url.as_str()).timeout(attempt_timeout).send().await {
            Ok(response) => {
                let status = response.status();
                if is_ready_http_status(status) {
                    tracing::info!(
                        container = %container_name,
                        url = %url,
                        status = status.as_u16(),
                        "instance passed post-start readiness probe"
                    );
                    return Ok(());
                }
                tracing::debug!(
                    container = %container_name,
                    url = %url,
                    status = status.as_u16(),
                    "instance readiness probe returned non-ready status; retrying"
                );
                last_probe_error = Some(format!("HTTP {status}"));
            }
            Err(err) => {
                tracing::debug!(
                    container = %container_name,
                    url = %url,
                    error = %err,
                    "instance readiness probe transport error; retrying"
                );
                last_probe_error = Some(err.to_string());
            }
        }

        let now = Instant::now();
        if now >= deadline {
            let detail = last_probe_error
                .as_deref()
                .unwrap_or("readiness deadline exceeded");
            return Err(format!(
                "instance '{container_name}' failed readiness check at {url} after {:?} (last probe: {detail})",
                options.timeout
            ));
        }

        let remaining = deadline.saturating_duration_since(now);
        tokio::time::sleep(options.poll_interval.min(remaining)).await;
    }
}

async fn rollback_created_container(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
    cause: String,
) -> String {
    tracing::warn!(
        container = %container_name,
        instance_id = %expected_instance_id,
        error = %cause,
        "rolling back newly created container after startup or readiness failure"
    );
    match runtime
        .remove_container(container_name, expected_instance_id, true)
        .await
    {
        Ok(()) | Err(PlatformError::NotFound { .. }) => {
            format!("{cause}; rolled back created container '{container_name}'")
        }
        Err(rb_err) => {
            tracing::error!(
                container = %container_name,
                instance_id = %expected_instance_id,
                rollback_error = %rb_err,
                "failed to roll back newly created container"
            );
            format!("{cause}; rollback removal of container '{container_name}' failed: {rb_err}")
        }
    }
}

fn build_managed_create_spec(
    spec: &InstanceSpec,
    expected_instance_id: &InstanceId,
    node_id: backplane_domain::NodeId,
    data_dir: PathBuf,
) -> CreateContainerSpec {
    let labels = BTreeMap::from([
        (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
        (
            LABEL_INSTANCE_ID.to_owned(),
            expected_instance_id.as_str().to_owned(),
        ),
        (LABEL_NODE_ID.to_owned(), node_id.to_string()),
        (LABEL_PROFILE.to_owned(), spec.profile.as_str().to_owned()),
    ]);

    CreateContainerSpec {
        name: spec.name.clone(),
        image: spec.image.clone(),
        command: hermes_gateway_command(),
        labels,
        env: spec.env.clone(),
        host_port: spec.host_port,
        data_dir,
        memory_bytes: spec.memory_bytes,
        cpus: spec.cpus,
        shm_bytes: spec.shm_bytes,
        pids_limit: spec.pids_limit,
    }
}

struct UpdateRollbackContext<'a> {
    container_name: &'a str,
    backup_name: &'a str,
    expected_instance_id: &'a str,
    remove_new: bool,
    restore_running: bool,
}

async fn rollback_updated_container(
    runtime: &dyn ContainerRuntime,
    ctx: UpdateRollbackContext<'_>,
    cause: String,
) -> String {
    tracing::warn!(
        container = %ctx.container_name,
        backup = %ctx.backup_name,
        instance_id = %ctx.expected_instance_id,
        error = %cause,
        "rolling back failed container update to previous backup container"
    );

    let mut notes = Vec::new();

    if ctx.remove_new {
        match runtime
            .remove_container(ctx.container_name, ctx.expected_instance_id, true)
            .await
        {
            Ok(()) | Err(PlatformError::NotFound { .. }) => {}
            Err(err) => notes.push(format!("failed removing new container: {err}")),
        }
    }

    match runtime
        .rename_container(
            ctx.backup_name,
            ctx.expected_instance_id,
            ctx.container_name,
        )
        .await
    {
        Ok(()) if ctx.restore_running => {
            if let Err(err) = runtime
                .start_container(ctx.container_name, ctx.expected_instance_id)
                .await
            {
                notes.push(format!(
                    "failed restarting restored backup container: {err}"
                ));
            }
        }
        Ok(()) => {}
        Err(err) => notes.push(format!(
            "failed renaming backup '{}' back to '{}': {err}",
            ctx.backup_name, ctx.container_name
        )),
    }

    if notes.is_empty() {
        format!(
            "{cause}; rolled back container '{}' from backup '{}'",
            ctx.container_name, ctx.backup_name
        )
    } else {
        format!("{cause}; rollback encountered errors: {}", notes.join("; "))
    }
}

fn short_backup_suffix(job_id: &str) -> String {
    let cleaned: String = job_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .take(8)
        .collect();
    if cleaned.is_empty() {
        "prev".to_owned()
    } else {
        cleaned
    }
}

async fn execute_update_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
    readiness: ReadinessOptions,
) -> Result<serde_json::Value, String> {
    let payload: UpdateInstanceJobPayload = serde_json::from_str(&job.payload_json)
        .map_err(|err| format!("invalid update_instance job payload: {err}"))?;

    payload
        .old_spec
        .validate()
        .map_err(|err| format!("update_instance old_spec validation failed: {err}"))?;
    payload
        .new_spec
        .validate()
        .map_err(|err| format!("update_instance new_spec validation failed: {err}"))?;

    if payload.new_spec.node_id != config.node_id || payload.old_spec.node_id != config.node_id {
        return Err(format!(
            "update_instance spec node_id {} does not match agent node_id {}",
            payload.new_spec.node_id, config.node_id
        ));
    }
    if payload.old_spec.name != payload.new_spec.name {
        return Err(format!(
            "update_instance cannot rename instance from '{}' to '{}'",
            payload.old_spec.name, payload.new_spec.name
        ));
    }

    let expected_instance_id = InstanceId::deterministic(config.node_id, &payload.new_spec.name);
    if payload.instance_id != expected_instance_id {
        return Err(format!(
            "update_instance payload instance_id '{}' does not match expected '{}'",
            payload.instance_id, expected_instance_id
        ));
    }
    if job
        .instance_id
        .as_deref()
        .is_some_and(|jid| jid != expected_instance_id.as_str())
    {
        return Err(format!(
            "job instance_id {:?} disagrees with payload instance_id '{}'",
            job.instance_id, expected_instance_id
        ));
    }

    let data_dir = resolve_instance_data_dir(
        &config.data_root,
        &payload.new_spec.name,
        payload.new_spec.data_dir.as_deref(),
    )?;

    let existing = runtime
        .inspect_container(&payload.new_spec.name)
        .await
        .map_err(|err| {
            format!(
                "cannot update instance '{}': failed inspecting existing container: {err}",
                payload.new_spec.name
            )
        })?;
    verify_managed_labels(&existing, expected_instance_id.as_str()).map_err(|err| {
        format!(
            "refusing to update unmanaged container '{}': {err}",
            payload.new_spec.name
        )
    })?;

    let was_running = existing.state.eq_ignore_ascii_case("running");
    let backup_name = format!(
        "{}-update-backup-{}",
        payload.new_spec.name,
        short_backup_suffix(&job.id)
    );

    runtime
        .stop_container(&existing.name, expected_instance_id.as_str())
        .await
        .map_err(|err| {
            format!(
                "failed to stop existing container '{}' before update: {err}",
                existing.name
            )
        })?;

    if let Err(err) = runtime
        .rename_container(&existing.id, expected_instance_id.as_str(), &backup_name)
        .await
    {
        if was_running {
            let _ = runtime
                .start_container(&existing.name, expected_instance_id.as_str())
                .await;
        }
        return Err(format!(
            "failed to rename container '{}' to backup '{}' before update: {err}",
            existing.name, backup_name
        ));
    }

    let create_spec = build_managed_create_spec(
        &payload.new_spec,
        &expected_instance_id,
        config.node_id,
        data_dir.clone(),
    );

    let container_id = match runtime.create_container(&create_spec).await {
        Ok(id) => id,
        Err(err) => {
            let msg = rollback_updated_container(
                runtime,
                UpdateRollbackContext {
                    container_name: &payload.new_spec.name,
                    backup_name: &backup_name,
                    expected_instance_id: expected_instance_id.as_str(),
                    remove_new: false,
                    restore_running: was_running,
                },
                format!(
                    "failed to create updated container '{}' with image '{}': {err}",
                    payload.new_spec.name, payload.new_spec.image
                ),
            )
            .await;
            return Err(msg);
        }
    };

    if let Err(err) = runtime
        .start_container(&create_spec.name, expected_instance_id.as_str())
        .await
    {
        let msg = rollback_updated_container(
            runtime,
            UpdateRollbackContext {
                container_name: &create_spec.name,
                backup_name: &backup_name,
                expected_instance_id: expected_instance_id.as_str(),
                remove_new: true,
                restore_running: was_running,
            },
            format!(
                "failed to start updated container '{}': {err}",
                create_spec.name
            ),
        )
        .await;
        return Err(msg);
    }

    if let Err(err) = wait_for_instance_ready(
        runtime,
        &create_spec.name,
        Some(payload.new_spec.host_port),
        readiness,
    )
    .await
    {
        let msg = rollback_updated_container(
            runtime,
            UpdateRollbackContext {
                container_name: &create_spec.name,
                backup_name: &backup_name,
                expected_instance_id: expected_instance_id.as_str(),
                remove_new: true,
                restore_running: was_running,
            },
            format!("updated container readiness check failed: {err}"),
        )
        .await;
        return Err(msg);
    }

    let backup_removed = match runtime
        .remove_container(&backup_name, expected_instance_id.as_str(), true)
        .await
    {
        Ok(()) | Err(PlatformError::NotFound { .. }) => true,
        Err(err) => {
            tracing::warn!(
                backup = %backup_name,
                error = %err,
                "updated container is ready, but removing backup container failed"
            );
            false
        }
    };

    let inspected_new = runtime.inspect_container(&create_spec.name).await.ok();
    let version = inspected_new.as_ref().and_then(|c| c.version.clone());
    let image_digest = inspected_new.as_ref().and_then(|c| c.image_digest.clone());
    let image_created_at = inspected_new
        .as_ref()
        .and_then(|c| c.image_created_at.clone());

    Ok(serde_json::json!({
        "action": "update",
        "container_id": container_id,
        "name": create_spec.name,
        "previous_image": payload.old_spec.image,
        "image": payload.new_spec.image,
        "profile": payload.new_spec.profile.as_str(),
        "target_revision": payload.target_revision,
        "ready": true,
        "backup_removed": backup_removed,
        "data_dir": data_dir.display().to_string(),
        "version": version,
        "image_digest": image_digest,
        "image_created_at": image_created_at,
    }))
}

async fn execute_create_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
    readiness: ReadinessOptions,
) -> Result<serde_json::Value, String> {
    let payload: CreateInstanceJobPayload = serde_json::from_str(&job.payload_json)
        .map_err(|err| format!("invalid create_instance job payload: {err}"))?;

    payload
        .spec
        .validate()
        .map_err(|err| format!("create_instance spec validation failed: {err}"))?;

    if payload.spec.node_id != config.node_id {
        return Err(format!(
            "create_instance spec node_id {} does not match agent node_id {}",
            payload.spec.node_id, config.node_id
        ));
    }

    let expected_instance_id = InstanceId::deterministic(config.node_id, &payload.spec.name);
    if payload.instance_id != expected_instance_id {
        return Err(format!(
            "create_instance payload instance_id '{}' does not match expected '{}'",
            payload.instance_id, expected_instance_id
        ));
    }
    if job
        .instance_id
        .as_deref()
        .is_some_and(|jid| jid != expected_instance_id.as_str())
    {
        return Err(format!(
            "job instance_id {:?} disagrees with payload instance_id '{}'",
            job.instance_id, expected_instance_id
        ));
    }

    let data_dir = resolve_instance_data_dir(
        &config.data_root,
        &payload.spec.name,
        payload.spec.data_dir.as_deref(),
    )?;

    match runtime.inspect_container(&payload.spec.name).await {
        Ok(existing) => {
            verify_managed_labels(&existing, expected_instance_id.as_str()).map_err(|err| {
                format!(
                    "refusing to adopt existing container '{}': {err}",
                    payload.spec.name
                )
            })?;
            runtime
                .start_container(&existing.name, expected_instance_id.as_str())
                .await
                .map_err(|err| err.to_string())?;
            wait_for_instance_ready(
                runtime,
                &existing.name,
                Some(payload.spec.host_port),
                readiness,
            )
            .await?;
            return Ok(serde_json::json!({
                "container_id": existing.id,
                "created": false,
                "started": true,
                "ready": true,
                "data_dir": data_dir.display().to_string(),
            }));
        }
        Err(PlatformError::NotFound { .. }) => {}
        Err(err) => return Err(err.to_string()),
    }

    let create_spec = build_managed_create_spec(
        &payload.spec,
        &expected_instance_id,
        config.node_id,
        data_dir.clone(),
    );

    let container_id = runtime
        .create_container(&create_spec)
        .await
        .map_err(|err| err.to_string())?;

    if let Err(err) = runtime
        .start_container(&create_spec.name, expected_instance_id.as_str())
        .await
    {
        let msg = rollback_created_container(
            runtime,
            &create_spec.name,
            expected_instance_id.as_str(),
            format!("failed to start container '{}': {err}", create_spec.name),
        )
        .await;
        return Err(msg);
    }

    if let Err(err) = wait_for_instance_ready(
        runtime,
        &create_spec.name,
        Some(payload.spec.host_port),
        readiness,
    )
    .await
    {
        let msg = rollback_created_container(
            runtime,
            &create_spec.name,
            expected_instance_id.as_str(),
            format!("post-start readiness check failed: {err}"),
        )
        .await;
        return Err(msg);
    }

    Ok(serde_json::json!({
        "container_id": container_id,
        "created": true,
        "started": true,
        "ready": true,
        "data_dir": data_dir.display().to_string(),
    }))
}

fn parse_action_payload(job: &AgentJob) -> Result<InstanceActionJobPayload, String> {
    let payload: InstanceActionJobPayload = serde_json::from_str(&job.payload_json)
        .map_err(|err| format!("invalid {} job payload: {err}", job.kind))?;

    if payload.name.trim().is_empty() {
        return Err("action payload container name must not be empty".to_owned());
    }
    if let Some(port) = payload.host_port {
        validate_host_port(port)
            .map_err(|err| format!("invalid {} job payload host_port: {err}", job.kind))?;
    }
    if job
        .instance_id
        .as_deref()
        .is_some_and(|jid| jid != payload.instance_id.as_str())
    {
        return Err(format!(
            "job instance_id {:?} disagrees with payload instance_id '{}'",
            job.instance_id, payload.instance_id
        ));
    }

    Ok(payload)
}

async fn execute_start_instance(
    runtime: &dyn ContainerRuntime,
    job: &AgentJob,
    readiness: ReadinessOptions,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    runtime
        .start_container(&payload.name, payload.instance_id.as_str())
        .await
        .map_err(|err| err.to_string())?;
    wait_for_instance_ready(runtime, &payload.name, payload.host_port, readiness).await?;
    Ok(serde_json::json!({
        "action": "start",
        "name": payload.name,
        "ready": true,
    }))
}

async fn execute_stop_instance(
    runtime: &dyn ContainerRuntime,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    runtime
        .stop_container(&payload.name, payload.instance_id.as_str())
        .await
        .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "action": "stop",
        "name": payload.name,
    }))
}

async fn execute_restart_instance(
    runtime: &dyn ContainerRuntime,
    job: &AgentJob,
    readiness: ReadinessOptions,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    runtime
        .restart_container(&payload.name, payload.instance_id.as_str())
        .await
        .map_err(|err| err.to_string())?;
    wait_for_instance_ready(runtime, &payload.name, payload.host_port, readiness).await?;
    Ok(serde_json::json!({
        "action": "restart",
        "name": payload.name,
        "ready": true,
    }))
}

async fn execute_delete_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    let already_absent = match runtime
        .remove_container(&payload.name, payload.instance_id.as_str(), true)
        .await
    {
        Ok(()) => false,
        Err(PlatformError::NotFound { .. }) => true,
        Err(err) => return Err(err.to_string()),
    };

    let data_deleted = if payload.delete_data {
        let data_root = config.data_root.clone();
        let instance_name = payload.name.clone();
        let requested_dir = payload.data_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let Some(existing_dir) = resolve_existing_instance_data_dir(
                &data_root,
                &instance_name,
                requested_dir.as_deref(),
            )?
            else {
                return Ok(false);
            };
            remove_dir_all_under_root(&data_root, &existing_dir).map_err(|err| {
                format!(
                    "failed to remove instance data directory '{}': {err}",
                    existing_dir.display()
                )
            })
        })
        .await
        .map_err(|err| format!("data cleanup task panicked: {err}"))??
    } else {
        false
    };

    Ok(serde_json::json!({
        "action": "delete",
        "name": payload.name,
        "already_absent": already_absent,
        "delete_data": payload.delete_data,
        "data_deleted": data_deleted,
    }))
}

async fn ensure_container_managed_or_absent(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
) -> Result<(), String> {
    match runtime.inspect_container(container_name).await {
        Ok(existing) => {
            verify_managed_labels(&existing, expected_instance_id).map_err(|err| err.to_string())
        }
        Err(PlatformError::NotFound { .. }) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

async fn execute_archive_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    validate_instance_name(&payload.name).map_err(|err| err.to_string())?;

    ensure_container_managed_or_absent(runtime, &payload.name, payload.instance_id.as_str())
        .await?;

    let data_root = config.data_root.clone();
    let archive_root = config.resolved_archive_root();
    let instance_name = payload.name.clone();
    let requested_dir = payload.data_dir.clone();

    let (data_dir, artifact) = tokio::task::spawn_blocking(move || {
        let data_dir = resolve_existing_instance_data_dir(
            &data_root,
            &instance_name,
            requested_dir.as_deref(),
        )?
        .ok_or_else(|| {
            format!(
                "instance data directory for '{instance_name}' does not exist under '{}'",
                data_root.display()
            )
        })?;
        let artifact = create_instance_archive(
            &archive_root,
            &data_dir,
            &instance_name,
            RemoveMode::Archive,
        )?;
        Ok::<_, String>((data_dir, artifact))
    })
    .await
    .map_err(|err| format!("archive task panicked: {err}"))??;

    match runtime
        .remove_container(&payload.name, payload.instance_id.as_str(), true)
        .await
    {
        Ok(()) | Err(PlatformError::NotFound { .. }) => {}
        Err(err) => return Err(err.to_string()),
    }

    if payload.delete_data {
        let data_root = config.data_root.clone();
        tokio::task::spawn_blocking(move || {
            remove_dir_all_under_root(&data_root, &data_dir).map_err(|err| {
                format!(
                    "failed to remove instance data directory '{}': {err}",
                    data_dir.display()
                )
            })
        })
        .await
        .map_err(|err| format!("archive data cleanup task panicked: {err}"))??;
    }

    serde_json::to_value(&artifact)
        .map_err(|err| format!("failed to serialize archive result: {err}"))
}

async fn execute_export_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    validate_instance_name(&payload.name).map_err(|err| err.to_string())?;

    ensure_container_managed_or_absent(runtime, &payload.name, payload.instance_id.as_str())
        .await?;

    let data_root = config.data_root.clone();
    let archive_root = config.resolved_archive_root();
    let instance_name = payload.name.clone();
    let requested_dir = payload.data_dir.clone();

    let artifact = tokio::task::spawn_blocking(move || {
        let data_dir = resolve_existing_instance_data_dir(
            &data_root,
            &instance_name,
            requested_dir.as_deref(),
        )?
        .ok_or_else(|| {
            format!(
                "instance data directory for '{instance_name}' does not exist under '{}'",
                data_root.display()
            )
        })?;
        create_instance_archive(&archive_root, &data_dir, &instance_name, RemoveMode::Export)
    })
    .await
    .map_err(|err| format!("export task panicked: {err}"))??;

    serde_json::to_value(&artifact)
        .map_err(|err| format!("failed to serialize export result: {err}"))
}

#[cfg(test)]
mod tests {
    use backplane_domain::{InstanceProfile, InstanceSpec, NodeId};
    use backplane_platform::{FakePlatform, FakeRuntimeCall, RuntimeContainer};
    use uuid::Uuid;

    use super::*;

    fn test_config(node_id: NodeId, data_root: PathBuf) -> AgentConfig {
        AgentConfig {
            control_url: "http://127.0.0.1:8080".to_owned(),
            agent_token: "test-token".to_owned(),
            node_id,
            node_name: "test-node".to_owned(),
            podman_socket: None,
            data_root,
            archive_root: None,
            interval_secs: 10,
            ready_timeout_secs: 2,
            once: true,
        }
    }

    fn fast_readiness() -> ReadinessOptions {
        ReadinessOptions {
            timeout: Duration::from_millis(120),
            poll_interval: Duration::from_millis(25),
            http_timeout: Duration::from_millis(50),
            no_port_settle_duration: Duration::from_millis(60),
        }
    }

    #[test]
    fn resolve_instance_data_dir_enforces_root_boundary() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let root = temp.path().join("instances");

        let default_dir = resolve_instance_data_dir(&root, "hermes-a", None)
            .expect("default data_dir resolves under root");
        assert!(default_dir.is_dir());
        assert!(default_dir.ends_with("hermes-a"));

        let rel_dir = resolve_instance_data_dir(&root, "hermes-b", Some("custom/hermes-b"))
            .expect("relative data_dir resolves under root");
        assert!(rel_dir.is_dir());
        assert!(rel_dir.ends_with("custom/hermes-b"));

        let abs_inside = root.join("hermes-c");
        let abs_dir = resolve_instance_data_dir(&root, "hermes-c", abs_inside.to_str())
            .expect("absolute path under root allowed");
        assert!(abs_dir.is_dir());

        assert!(
            resolve_instance_data_dir(&root, "hermes-d", Some("../escape")).is_err(),
            "parent traversal must be rejected"
        );
        assert!(
            resolve_instance_data_dir(&root, "hermes-e", Some("/etc/passwd")).is_err(),
            "absolute path outside root must be rejected"
        );
        assert!(
            resolve_instance_data_dir(&root, "hermes-f", root.to_str()).is_err(),
            "data root itself must be rejected"
        );
    }

    #[test]
    fn is_ready_http_status_accepts_sub_500_and_rejects_5xx() {
        for ok_status in [
            reqwest::StatusCode::OK,
            reqwest::StatusCode::FOUND,
            reqwest::StatusCode::UNAUTHORIZED,
            reqwest::StatusCode::FORBIDDEN,
        ] {
            assert!(
                is_ready_http_status(ok_status),
                "expected {ok_status} to count as ready"
            );
        }

        for not_ready in [
            reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            reqwest::StatusCode::BAD_GATEWAY,
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            reqwest::StatusCode::GATEWAY_TIMEOUT,
        ] {
            assert!(
                !is_ready_http_status(not_ready),
                "expected {not_ready} to keep polling"
            );
        }
    }

    #[tokio::test]
    async fn legacy_action_payload_without_host_port_checks_container_state_without_http_probe() {
        let temp = tempfile::tempdir().expect("temp data root");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-legacy");
        let cfg = test_config(node_id, temp.path().join("instances"));

        let platform = FakePlatform::with_containers(vec![RuntimeContainer {
            id: "cid-legacy".to_owned(),
            name: "hermes-legacy".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "exited".to_owned(),
            status_text: Some("Exited (0)".to_owned()),
            health: None,
            ports: Vec::new(),
            labels: BTreeMap::from([
                (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                (
                    LABEL_INSTANCE_ID.to_owned(),
                    instance_id.as_str().to_owned(),
                ),
                (LABEL_NODE_ID.to_owned(), node_id.to_string()),
            ]),
            restart_count: None,
            version: None,
            image_digest: None,
            image_created_at: None,
        }]);
        let rt = platform.fake_runtime();

        // Legacy payload omits host_port completely.
        let legacy_json = format!(
            r#"{{"instance_id":"{}","name":"hermes-legacy"}}"#,
            instance_id.as_str()
        );
        let job = AgentJob {
            id: "job-legacy-start".to_owned(),
            kind: JobKind::StartInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: legacy_json,
        };

        let ok_res = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(ok_res.status, JobResultStatus::Succeeded);

        // If container exits instead of staying running, state check still fails without removing container.
        rt.set_post_start_state(Some("exited".to_owned()));
        let fail_res = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(fail_res.status, JobResultStatus::Failed);
        assert!(
            fail_res
                .error
                .as_deref()
                .unwrap_or("")
                .contains("not running")
        );
        assert!(rt.inspect_container("hermes-legacy").await.is_ok());
    }

    #[tokio::test]
    async fn create_rolls_back_when_start_fails() {
        let temp = tempfile::tempdir().expect("temp data root");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-start-err");
        let cfg = test_config(node_id, temp.path().join("instances"));

        let platform = FakePlatform::with_containers(Vec::new());
        let rt = platform.fake_runtime();
        rt.set_start_failure(Some("simulated start error".to_owned()));

        let spec = InstanceSpec {
            name: "hermes-start-err".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            host_port: 19250,
            profile: InstanceProfile::Headless,
            data_dir: None,
            memory_bytes: None,
            cpus: None,
            shm_bytes: None,
            pids_limit: None,
            disk_bytes: None,
            env: BTreeMap::new(),
        };
        let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
            instance_id: instance_id.clone(),
            revision: 1,
            spec,
        })
        .expect("serialize create payload");

        let job = AgentJob {
            id: "job-start-err".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        };

        let result = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(result.status, JobResultStatus::Failed);
        assert!(
            result
                .error
                .as_deref()
                .unwrap_or("")
                .contains("rolled back")
        );

        let calls = rt.calls();
        assert!(matches!(calls.first(), Some(FakeRuntimeCall::Create(_))));
        assert!(matches!(
            calls.last(),
            Some(FakeRuntimeCall::Remove {
                target,
                force: true,
                ..
            }) if target == "hermes-start-err"
        ));
        assert!(matches!(
            rt.inspect_container("hermes-start-err").await,
            Err(PlatformError::NotFound { .. })
        ));
    }

    #[tokio::test]
    async fn create_rolls_back_when_restart_count_is_nonzero() {
        let temp = tempfile::tempdir().expect("temp data root");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-crashloop");
        let cfg = test_config(node_id, temp.path().join("instances"));

        let platform = FakePlatform::with_containers(Vec::new());
        let rt = platform.fake_runtime();
        rt.set_post_start_restart_count(Some(2));

        let spec = InstanceSpec {
            name: "hermes-crashloop".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            host_port: 19251,
            profile: InstanceProfile::Headless,
            data_dir: None,
            memory_bytes: None,
            cpus: None,
            shm_bytes: None,
            pids_limit: None,
            disk_bytes: None,
            env: BTreeMap::new(),
        };
        let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
            instance_id: instance_id.clone(),
            revision: 1,
            spec,
        })
        .expect("serialize create payload");

        let job = AgentJob {
            id: "job-crashloop".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        };

        let result = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(result.status, JobResultStatus::Failed);
        let err_msg = result.error.as_deref().unwrap_or("");
        assert!(err_msg.contains("restart_count=2"));
        assert!(err_msg.contains("rolled back"));
        assert!(matches!(
            rt.inspect_container("hermes-crashloop").await,
            Err(PlatformError::NotFound { .. })
        ));
    }

    #[tokio::test]
    async fn export_archive_and_delete_data_jobs_enforce_safety_and_cleanup() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let data_root = temp.path().join("data/instances");
        let archive_root = temp.path().join("data/archives");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-backup");

        let inst_data = data_root.join("hermes-backup");
        fs::create_dir_all(inst_data.join("state")).expect("create state dir");
        fs::write(inst_data.join("config.toml"), b"mode = \"prod\"\n").expect("write config");
        fs::write(inst_data.join("gateway.lock"), b"lock").expect("write lock");
        fs::write(inst_data.join("state/gw.heartbeat"), b"hb").expect("write heartbeat");

        let mut cfg = test_config(node_id, data_root.clone());
        cfg.archive_root = Some(archive_root.clone());

        let managed_container = RuntimeContainer {
            id: "cid-backup".to_owned(),
            name: "hermes-backup".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 5m".to_owned()),
            health: None,
            ports: Vec::new(),
            labels: BTreeMap::from([
                (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                (
                    LABEL_INSTANCE_ID.to_owned(),
                    instance_id.as_str().to_owned(),
                ),
                (LABEL_NODE_ID.to_owned(), node_id.to_string()),
            ]),
            restart_count: None,
            version: None,
            image_digest: None,
            image_created_at: None,
        };

        let platform = FakePlatform::with_containers(vec![managed_container]);
        let rt = platform.fake_runtime();

        // 1. Export creates ZIP, leaves container running and data intact.
        let export_job = AgentJob {
            id: "job-export".to_owned(),
            kind: JobKind::ExportInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: instance_id.clone(),
                name: "hermes-backup".to_owned(),
                host_port: None,
                data_dir: None,
                delete_data: false,
            })
            .expect("serialize export payload"),
        };
        let export_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &export_job, fast_readiness()).await;
        assert_eq!(export_res.status, JobResultStatus::Succeeded);
        let export_val = export_res.result.expect("export result JSON");
        assert_eq!(export_val["mode"], "export");
        assert!(Path::new(export_val["archive_path"].as_str().expect("archive_path")).is_file());
        assert!(rt.inspect_container("hermes-backup").await.is_ok());
        assert!(inst_data.is_dir());

        // 2. Archive with delete_data=true creates ZIP, removes container, and removes data dir.
        let archive_job = AgentJob {
            id: "job-archive".to_owned(),
            kind: JobKind::ArchiveInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: instance_id.clone(),
                name: "hermes-backup".to_owned(),
                host_port: None,
                data_dir: None,
                delete_data: true,
            })
            .expect("serialize archive payload"),
        };
        let archive_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &archive_job, fast_readiness()).await;
        assert_eq!(archive_res.status, JobResultStatus::Succeeded);
        let archive_val = archive_res.result.expect("archive result JSON");
        assert_eq!(archive_val["mode"], "archive");
        assert!(Path::new(archive_val["archive_path"].as_str().expect("archive_path")).is_file());
        assert!(matches!(
            rt.inspect_container("hermes-backup").await,
            Err(PlatformError::NotFound { .. })
        ));
        assert!(!inst_data.exists(), "delete_data=true must remove data dir");

        // 3. Archive when data dir is missing returns clear error.
        let missing_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &archive_job, fast_readiness()).await;
        assert_eq!(missing_res.status, JobResultStatus::Failed);
        assert!(
            missing_res
                .error
                .as_deref()
                .unwrap_or("")
                .contains("does not exist")
        );

        // 4. Archive when container is already absent still archives existing data dir.
        let absent_data = data_root.join("hermes-absent");
        fs::create_dir_all(&absent_data).expect("create absent data");
        fs::write(absent_data.join("data.txt"), b"orphan-data").expect("write orphan data");
        let absent_id = InstanceId::deterministic(node_id, "hermes-absent");
        let absent_archive_job = AgentJob {
            id: "job-archive-absent".to_owned(),
            kind: JobKind::ArchiveInstance,
            node_id,
            instance_id: Some(absent_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: absent_id.clone(),
                name: "hermes-absent".to_owned(),
                host_port: None,
                data_dir: None,
                delete_data: false,
            })
            .expect("serialize absent archive payload"),
        };
        let absent_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &absent_archive_job, fast_readiness())
                .await;
        assert_eq!(absent_res.status, JobResultStatus::Succeeded);
        assert!(absent_data.is_dir(), "delete_data=false keeps data dir");

        // 5. Delete with delete_data=true cleans up data even when container is absent.
        let delete_absent_job = AgentJob {
            id: "job-delete-absent".to_owned(),
            kind: JobKind::DeleteInstance,
            node_id,
            instance_id: Some(absent_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: absent_id,
                name: "hermes-absent".to_owned(),
                host_port: None,
                data_dir: None,
                delete_data: true,
            })
            .expect("serialize delete absent payload"),
        };
        let del_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &delete_absent_job, fast_readiness())
                .await;
        assert_eq!(del_res.status, JobResultStatus::Succeeded);
        assert_eq!(
            del_res
                .result
                .as_ref()
                .and_then(|v| v["already_absent"].as_bool()),
            Some(true)
        );
        assert_eq!(
            del_res
                .result
                .as_ref()
                .and_then(|v| v["data_deleted"].as_bool()),
            Some(true)
        );
        assert!(!absent_data.exists());
    }

    #[tokio::test]
    async fn unmanaged_container_rejected_for_export_archive_and_delete_with_data() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let data_root = temp.path().join("data/instances");
        let archive_root = temp.path().join("data/archives");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-dai");

        let inst_data = data_root.join("hermes-dai");
        fs::create_dir_all(&inst_data).expect("create data dir");
        fs::write(inst_data.join("keep.txt"), b"do-not-touch").expect("write file");

        let mut cfg = test_config(node_id, data_root);
        cfg.archive_root = Some(archive_root.clone());

        let platform = FakePlatform::with_containers(vec![RuntimeContainer {
            id: "cid-unm".to_owned(),
            name: "hermes-dai".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 1h".to_owned()),
            health: None,
            ports: Vec::new(),
            labels: BTreeMap::new(),
            restart_count: None,
            version: None,
            image_digest: None,
            image_created_at: None,
        }]);
        let rt = platform.fake_runtime();

        let payload_json = serde_json::to_string(&InstanceActionJobPayload {
            instance_id: instance_id.clone(),
            name: "hermes-dai".to_owned(),
            host_port: None,
            data_dir: None,
            delete_data: true,
        })
        .expect("serialize payload");

        for kind in [
            JobKind::ExportInstance,
            JobKind::ArchiveInstance,
            JobKind::DeleteInstance,
        ] {
            let job = AgentJob {
                id: format!("job-unm-{}", kind.as_str()),
                kind,
                node_id,
                instance_id: Some(instance_id.as_str().to_owned()),
                payload_json: payload_json.clone(),
            };
            let res = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
            assert_eq!(res.status, JobResultStatus::Failed, "kind={kind}");
            assert!(
                res.error.as_deref().unwrap_or("").contains("not managed"),
                "expected unmanaged error for {kind}, got {:?}",
                res.error
            );
        }

        assert!(
            rt.calls().is_empty(),
            "must never mutate unmanaged container"
        );
        assert!(
            inst_data.join("keep.txt").is_file(),
            "data dir must remain intact"
        );
        assert!(!archive_root.exists(), "no archive should be created");
    }

    #[tokio::test]
    async fn update_instance_rolls_back_on_create_start_and_readiness_failure() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let data_root = temp.path().join("instances");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-upd");
        let cfg = test_config(node_id, data_root);

        let old_spec = InstanceSpec {
            name: "hermes-upd".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
            host_port: 19260,
            profile: InstanceProfile::Desktop,
            data_dir: None,
            memory_bytes: Some(4 * 1024 * 1024 * 1024),
            cpus: Some(2.0),
            shm_bytes: Some(512 * 1024 * 1024),
            pids_limit: Some(512),
            disk_bytes: None,
            env: BTreeMap::new(),
        };
        let mut new_spec = old_spec.clone();
        new_spec.image = "ghcr.io/hermes/hermes-desktop:v2".to_owned();

        let job = AgentJob {
            id: "job-upd-rollback-1".to_owned(),
            kind: JobKind::UpdateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&UpdateInstanceJobPayload {
                instance_id: instance_id.clone(),
                old_spec,
                new_spec,
                target_revision: 2,
            })
            .expect("serialize update payload"),
        };

        // Case 1: create_container fails -> backup renamed back & restarted.
        let base_container = RuntimeContainer {
            id: "cid-v1".to_owned(),
            name: "hermes-upd".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 10m".to_owned()),
            health: None,
            ports: Vec::new(),
            labels: BTreeMap::from([
                (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                (
                    LABEL_INSTANCE_ID.to_owned(),
                    instance_id.as_str().to_owned(),
                ),
                (LABEL_NODE_ID.to_owned(), node_id.to_string()),
                (LABEL_PROFILE.to_owned(), "desktop".to_owned()),
            ]),
            restart_count: None,
            version: Some("1.0.0".to_owned()),
            image_digest: None,
            image_created_at: None,
        };

        let platform_create_fail = FakePlatform::with_containers(vec![base_container.clone()]);
        let rt1 = platform_create_fail.fake_runtime();
        rt1.set_create_failure(Some("image pull failed".to_owned()));

        let res1 = execute_job_with_readiness(rt1.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(res1.status, JobResultStatus::Failed);
        assert!(res1.error.as_deref().unwrap_or("").contains("rolled back"));
        let restored1 = rt1
            .inspect_container("hermes-upd")
            .await
            .expect("old container restored");
        assert_eq!(restored1.image, "ghcr.io/hermes/hermes-desktop:v1");
        assert_eq!(restored1.state, "running");

        // Case 2: new image exits immediately on start -> new removed, backup renamed back & restarted.
        let platform_ready_fail = FakePlatform::with_containers(vec![base_container]);
        let rt2 = platform_ready_fail.fake_runtime();
        rt2.set_post_start_state_for_image(Some((
            "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
            "exited".to_owned(),
        )));

        let res2 = execute_job_with_readiness(rt2.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(res2.status, JobResultStatus::Failed);
        let err2 = res2.error.as_deref().unwrap_or("");
        assert!(err2.contains("not running"), "unexpected err: {err2}");
        assert!(err2.contains("rolled back"), "unexpected err: {err2}");
        let restored2 = rt2
            .inspect_container("hermes-upd")
            .await
            .expect("old container restored after readiness failure");
        assert_eq!(restored2.image, "ghcr.io/hermes/hermes-desktop:v1");
        assert_eq!(restored2.state, "running");
        assert_eq!(
            rt2.list_containers().await.expect("list").len(),
            1,
            "no leftover backup or broken new container"
        );
    }

    #[tokio::test]
    async fn update_instance_rejects_unmanaged_container() {
        let temp = tempfile::tempdir().expect("temp workspace");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-dai");
        let cfg = test_config(node_id, temp.path().join("instances"));

        let platform = FakePlatform::with_containers(vec![RuntimeContainer {
            id: "cid-unm".to_owned(),
            name: "hermes-dai".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 1h".to_owned()),
            health: None,
            ports: Vec::new(),
            labels: BTreeMap::new(),
            restart_count: None,
            version: None,
            image_digest: None,
            image_created_at: None,
        }]);
        let rt = platform.fake_runtime();

        let old_spec = InstanceSpec {
            name: "hermes-dai".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
            host_port: 19261,
            profile: InstanceProfile::Headless,
            data_dir: None,
            memory_bytes: None,
            cpus: None,
            shm_bytes: None,
            pids_limit: None,
            disk_bytes: None,
            env: BTreeMap::new(),
        };
        let mut new_spec = old_spec.clone();
        new_spec.image = "ghcr.io/hermes/hermes-desktop:v2".to_owned();

        let job = AgentJob {
            id: "job-upd-unm".to_owned(),
            kind: JobKind::UpdateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&UpdateInstanceJobPayload {
                instance_id,
                old_spec,
                new_spec,
                target_revision: 2,
            })
            .expect("serialize update payload"),
        };

        let res = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(res.status, JobResultStatus::Failed);
        assert!(res.error.as_deref().unwrap_or("").contains("not managed"));
        assert!(rt.calls().is_empty());
    }
}
