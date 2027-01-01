//! Typed lifecycle job validation, safe data directory resolution, post-start readiness checks,
//! rollback, and execution.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use backplane_domain::{
    AgentJob, ArchiveArtifactResult, CreateInstanceJobPayload, HERMES_GATEWAY_CMD,
    HERMES_GATEWAY_PORT, InstanceActionJobPayload, InstanceId, InstanceSpec, JobKind,
    JobResultRequest, JobResultStatus, LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE,
    LABEL_NODE_ID, LABEL_PROFILE, LABEL_URL, RemoveMode, UpdateInstanceJobPayload,
    UpdateResourcesJobPayload, WebappProvisioning, validate_host_port, validate_instance_name,
    validate_public_url, validate_webapp_username,
};
use backplane_platform::{
    ContainerRuntime, CreateContainerSpec, ExecSpec, PlatformError, UpdateContainerResourcesSpec,
    remove_dir_all_under_root, verify_managed_labels,
};
use tokio::time::Instant;
use uuid::Uuid;

use crate::archive::{
    PYTHON_ARCHIVE_SCRIPT, create_instance_archive, finalize_prebuilt_archive,
    parse_python_archive_skipped,
};
use crate::config::AgentConfig;

const HERMES_EXEC_USER: &str = "hermes";
const HERMES_EXEC_PATH: &str = "/opt/hermes/bin/hermes";
const CONTAINER_DATA_MOUNT: &str = "/opt/data";
const MAX_EXEC_STDERR_DETAIL_LEN: usize = 256;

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
        JobKind::UpdateResources => execute_update_resources(runtime, config, job).await,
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
    let mut labels = BTreeMap::from([
        (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
        (
            LABEL_INSTANCE_ID.to_owned(),
            expected_instance_id.as_str().to_owned(),
        ),
        (LABEL_NODE_ID.to_owned(), node_id.to_string()),
        (LABEL_PROFILE.to_owned(), spec.profile.as_str().to_owned()),
    ]);
    if let Some(url) = spec
        .public_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        labels.insert(LABEL_URL.to_owned(), url.to_owned());
    }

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

/// Parses a Hermes semantic/version string from `hermes --version` stdout.
#[must_use]
pub fn parse_hermes_version_output(stdout: &str) -> Option<String> {
    let line = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let token = line
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.'))
        .find_map(|word| {
            let candidate = word.strip_prefix('v').unwrap_or(word);
            let mut parts = candidate.split('.');
            let first = parts.next()?;
            let second = parts.next()?;
            if !first.is_empty()
                && first.chars().all(|c| c.is_ascii_digit())
                && second.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                Some(candidate.to_owned())
            } else {
                None
            }
        })?;
    if token.is_empty() || token.len() > 64 || token.chars().any(char::is_control) {
        return None;
    }
    Some(token)
}

fn truncate_detail(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= MAX_EXEC_STDERR_DETAIL_LEN {
        return trimmed.to_owned();
    }
    let mut end = MAX_EXEC_STDERR_DETAIL_LEN;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &trimmed[..end])
}

fn normalize_hermes_command(cmd: Vec<String>) -> Vec<String> {
    let mut normalized = cmd;
    if normalized.first().is_some_and(|c| c == HERMES_EXEC_PATH) {
        let mut args = normalized.split_off(1);
        normalized = vec![
            "/opt/hermes/.venv/bin/python".to_owned(),
            "-c".to_owned(),
            "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())".to_owned(),
        ];
        normalized.append(&mut args);
    }
    normalized
}

async fn run_hermes_exec_checked(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
    step_label: &str,
    cmd: Vec<String>,
    stdin: Option<Vec<u8>>,
) -> Result<(), String> {
    let spec = ExecSpec {
        cmd: normalize_hermes_command(cmd),
        user: Some(HERMES_EXEC_USER.to_owned()),
        stdin,
    };
    let output = runtime
        .exec_in_container(container_name, expected_instance_id, &spec)
        .await
        .map_err(|err| format!("webapp provisioning step '{step_label}' failed: {err}"))?;

    if output.exit_code != 0 {
        let detail = if !output.stderr.trim().is_empty() {
            truncate_detail(&output.stderr)
        } else {
            truncate_detail(&output.stdout)
        };
        if detail.is_empty() {
            return Err(format!(
                "webapp provisioning step '{step_label}' exited with status {}",
                output.exit_code
            ));
        }
        return Err(format!(
            "webapp provisioning step '{step_label}' exited with status {}: {detail}",
            output.exit_code
        ));
    }
    Ok(())
}

async fn provision_webapp(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
    webapp: &WebappProvisioning,
) -> Result<(), String> {
    let username = validate_webapp_username(&webapp.username)
        .map_err(|err| format!("invalid webapp provisioning username: {err}"))?;
    if webapp.password.is_empty() || webapp.password.contains(['\0', '\n', '\r']) {
        return Err("invalid webapp provisioning password".to_owned());
    }
    let public_url = match webapp.public_url.as_deref() {
        Some(raw) => Some(
            validate_public_url(raw)
                .map_err(|err| format!("invalid webapp provisioning public_url: {err}"))?,
        ),
        None => None,
    };

    let port_str = HERMES_GATEWAY_PORT.to_string();
    let mut config_steps: Vec<(&'static str, Vec<String>)> = vec![
        (
            "config set webapp.enabled",
            vec![
                HERMES_EXEC_PATH.to_owned(),
                "config".to_owned(),
                "set".to_owned(),
                "webapp.enabled".to_owned(),
                "true".to_owned(),
            ],
        ),
        (
            "config set webapp.host",
            vec![
                HERMES_EXEC_PATH.to_owned(),
                "config".to_owned(),
                "set".to_owned(),
                "webapp.host".to_owned(),
                "0.0.0.0".to_owned(),
            ],
        ),
        (
            "config set webapp.port",
            vec![
                HERMES_EXEC_PATH.to_owned(),
                "config".to_owned(),
                "set".to_owned(),
                "webapp.port".to_owned(),
                port_str,
            ],
        ),
    ];

    if let Some(url) = public_url {
        config_steps.push((
            "config set webapp.public_url",
            vec![
                HERMES_EXEC_PATH.to_owned(),
                "config".to_owned(),
                "set".to_owned(),
                "webapp.public_url".to_owned(),
                url,
            ],
        ));
    }

    for (label, cmd) in config_steps {
        run_hermes_exec_checked(
            runtime,
            container_name,
            expected_instance_id,
            label,
            cmd,
            None,
        )
        .await?;
    }

    let password_stdin = format!("{}\n", webapp.password).into_bytes();
    run_hermes_exec_checked(
        runtime,
        container_name,
        expected_instance_id,
        "webapp password",
        vec![
            HERMES_EXEC_PATH.to_owned(),
            "webapp".to_owned(),
            "password".to_owned(),
            "--username".to_owned(),
            username,
            "--password-stdin".to_owned(),
        ],
        Some(password_stdin),
    )
    .await?;

    Ok(())
}

struct ProbedRuntimeMetadata {
    container_id: Option<String>,
    version: Option<String>,
    image_digest: Option<String>,
    image_created_at: Option<String>,
}

async fn probe_runtime_metadata(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
) -> ProbedRuntimeMetadata {
    let inspected = runtime.inspect_container(container_name).await.ok();
    let container_id = inspected.as_ref().map(|c| c.id.clone());
    let mut version = inspected.as_ref().and_then(|c| c.version.clone());
    if version
        .as_deref()
        .is_some_and(|v| !v.chars().any(|c| c.is_ascii_digit()))
    {
        version = None;
    }
    let image_digest = inspected.as_ref().and_then(|c| c.image_digest.clone());
    let image_created_at = inspected.as_ref().and_then(|c| c.image_created_at.clone());

    if version.is_none() {
        let probe_spec = ExecSpec {
            cmd: normalize_hermes_command(vec![
                HERMES_EXEC_PATH.to_owned(),
                "--version".to_owned(),
            ]),
            user: Some(HERMES_EXEC_USER.to_owned()),
            stdin: None,
        };
        if let Some(output) = runtime
            .exec_in_container(container_name, expected_instance_id, &probe_spec)
            .await
            .ok()
            .filter(|out| out.exit_code == 0)
        {
            version = parse_hermes_version_output(&output.stdout);
        }
    }

    ProbedRuntimeMetadata {
        container_id,
        version,
        image_digest,
        image_created_at,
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

    let meta =
        probe_runtime_metadata(runtime, &create_spec.name, expected_instance_id.as_str()).await;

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
        "version": meta.version,
        "image_digest": meta.image_digest,
        "image_created_at": meta.image_created_at,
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
            if let Some(webapp) = &payload.webapp {
                provision_webapp(
                    runtime,
                    &existing.name,
                    expected_instance_id.as_str(),
                    webapp,
                )
                .await?;
            }
            wait_for_instance_ready(
                runtime,
                &existing.name,
                Some(payload.spec.host_port),
                readiness,
            )
            .await?;
            let meta =
                probe_runtime_metadata(runtime, &existing.name, expected_instance_id.as_str())
                    .await;
            return Ok(serde_json::json!({
                "container_id": existing.id,
                "created": false,
                "started": true,
                "ready": true,
                "data_dir": data_dir.display().to_string(),
                "webapp_provisioned": payload.webapp.is_some(),
                "webapp_username": payload.webapp.as_ref().map(|w| w.username.as_str()),
                "version": meta.version,
                "image_digest": meta.image_digest,
                "image_created_at": meta.image_created_at,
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

    if let Some(webapp) = &payload.webapp {
        let provision_outcome = provision_webapp(
            runtime,
            &create_spec.name,
            expected_instance_id.as_str(),
            webapp,
        )
        .await;
        if let Err(err) = provision_outcome {
            let msg = rollback_created_container(
                runtime,
                &create_spec.name,
                expected_instance_id.as_str(),
                err,
            )
            .await;
            return Err(msg);
        }
        if let Err(err) = runtime
            .restart_container(&create_spec.name, expected_instance_id.as_str())
            .await
        {
            let msg = rollback_created_container(
                runtime,
                &create_spec.name,
                expected_instance_id.as_str(),
                format!("failed to restart after webapp provisioning: {err}"),
            )
            .await;
            return Err(msg);
        }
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

    let meta =
        probe_runtime_metadata(runtime, &create_spec.name, expected_instance_id.as_str()).await;

    Ok(serde_json::json!({
        "container_id": container_id,
        "created": true,
        "started": true,
        "ready": true,
        "data_dir": data_dir.display().to_string(),
        "webapp_provisioned": payload.webapp.is_some(),
        "webapp_username": payload.webapp.as_ref().map(|w| w.username.as_str()),
        "version": meta.version,
        "image_digest": meta.image_digest,
        "image_created_at": meta.image_created_at,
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
    let meta = probe_runtime_metadata(runtime, &payload.name, payload.instance_id.as_str()).await;
    Ok(serde_json::json!({
        "action": "start",
        "container_id": meta.container_id,
        "name": payload.name,
        "ready": true,
        "version": meta.version,
        "image_digest": meta.image_digest,
        "image_created_at": meta.image_created_at,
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

async fn inspect_managed_running_state(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
) -> Result<bool, String> {
    match runtime.inspect_container(container_name).await {
        Ok(existing) => {
            verify_managed_labels(&existing, expected_instance_id)
                .map_err(|err| err.to_string())?;
            Ok(existing.state.eq_ignore_ascii_case("running"))
        }
        Err(PlatformError::NotFound { .. }) => Ok(false),
        Err(err) => Err(err.to_string()),
    }
}

async fn archive_instance_data(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    payload: &InstanceActionJobPayload,
    mode: RemoveMode,
) -> Result<(PathBuf, ArchiveArtifactResult), String> {
    validate_instance_name(&payload.name).map_err(|err| err.to_string())?;

    let container_running =
        inspect_managed_running_state(runtime, &payload.name, payload.instance_id.as_str()).await?;

    let data_root = config.data_root.clone();
    let archive_root = config.resolved_archive_root();
    let instance_name = payload.name.clone();
    let requested_dir = payload.data_dir.clone();

    let data_dir = tokio::task::spawn_blocking(move || {
        resolve_existing_instance_data_dir(&data_root, &instance_name, requested_dir.as_deref())?
            .ok_or_else(|| {
                format!(
                    "instance data directory for '{instance_name}' does not exist under '{}'",
                    data_root.display()
                )
            })
    })
    .await
    .map_err(|err| format!("archive directory resolution task panicked: {err}"))??;

    // Prefer executing a Python zipfile archiver inside the running container so subuid-owned
    // files (such as `.env`) are readable without host permission errors.
    if container_running {
        let short_id = Uuid::new_v4().simple().to_string();
        let temp_name = format!(".backplane-export-{}.zip.tmp", &short_id[..8]);
        let container_out_path = format!("{CONTAINER_DATA_MOUNT}/{temp_name}");
        let host_staged_path = data_dir.join(&temp_name);

        let exec_spec = ExecSpec {
            cmd: vec![
                "python3".to_owned(),
                "-c".to_owned(),
                PYTHON_ARCHIVE_SCRIPT.to_owned(),
                CONTAINER_DATA_MOUNT.to_owned(),
                container_out_path.clone(),
            ],
            user: None,
            stdin: None,
        };

        match runtime
            .exec_in_container(&payload.name, payload.instance_id.as_str(), &exec_spec)
            .await
        {
            Ok(out) if out.exit_code == 0 => {
                let skipped = parse_python_archive_skipped(&out.stdout);
                let staged_clone = host_staged_path.clone();
                let archive_root_clone = archive_root.clone();
                let instance_name_clone = payload.name.clone();
                let finalized = tokio::task::spawn_blocking(move || {
                    let staged_ready = fs::symlink_metadata(&staged_clone)
                        .ok()
                        .is_some_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() > 0);
                    if !staged_ready {
                        return Ok(None);
                    }
                    finalize_prebuilt_archive(
                        &archive_root_clone,
                        &staged_clone,
                        &instance_name_clone,
                        mode,
                        skipped,
                    )
                    .map(Some)
                })
                .await
                .map_err(|err| format!("archive finalization task panicked: {err}"))?;

                cleanup_staged_container_archive(
                    runtime,
                    &payload.name,
                    payload.instance_id.as_str(),
                    &host_staged_path,
                    &container_out_path,
                )
                .await;

                match finalized {
                    Ok(Some(artifact)) => return Ok((data_dir, artifact)),
                    Ok(None) => {
                        tracing::debug!(
                            container = %payload.name,
                            "in-container python archive did not produce a staged file; falling back to host archive"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            container = %payload.name,
                            error = %err,
                            "failed finalizing in-container archive; falling back to host archive"
                        );
                    }
                }
            }
            Ok(out) => {
                cleanup_staged_container_archive(
                    runtime,
                    &payload.name,
                    payload.instance_id.as_str(),
                    &host_staged_path,
                    &container_out_path,
                )
                .await;
                tracing::warn!(
                    container = %payload.name,
                    exit_code = out.exit_code,
                    stderr = %truncate_detail(&out.stderr),
                    "in-container python archive exited non-zero; falling back to host archive"
                );
            }
            Err(err) => {
                let _ = fs::remove_file(&host_staged_path);
                tracing::warn!(
                    container = %payload.name,
                    error = %err,
                    "in-container python archive exec failed; falling back to host archive"
                );
            }
        }
    }

    let data_dir_for_zip = data_dir.clone();
    let instance_name_for_zip = payload.name.clone();
    let artifact = tokio::task::spawn_blocking(move || {
        create_instance_archive(
            &archive_root,
            &data_dir_for_zip,
            &instance_name_for_zip,
            mode,
        )
    })
    .await
    .map_err(|err| format!("host archive task panicked: {err}"))??;

    Ok((data_dir, artifact))
}

async fn cleanup_staged_container_archive(
    runtime: &dyn ContainerRuntime,
    container_name: &str,
    expected_instance_id: &str,
    host_staged_path: &Path,
    container_out_path: &str,
) {
    match fs::remove_file(host_staged_path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => {
            let rm_spec = ExecSpec {
                cmd: vec![
                    "rm".to_owned(),
                    "-f".to_owned(),
                    "--".to_owned(),
                    container_out_path.to_owned(),
                ],
                user: None,
                stdin: None,
            };
            let _ = runtime
                .exec_in_container(container_name, expected_instance_id, &rm_spec)
                .await;
        }
    }
}

async fn execute_archive_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    let (data_dir, artifact) =
        archive_instance_data(runtime, config, &payload, RemoveMode::Archive).await?;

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
    let (_data_dir, artifact) =
        archive_instance_data(runtime, config, &payload, RemoveMode::Export).await?;

    serde_json::to_value(&artifact)
        .map_err(|err| format!("failed to serialize export result: {err}"))
}

async fn execute_update_resources(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload: UpdateResourcesJobPayload = serde_json::from_str(&job.payload_json)
        .map_err(|err| format!("invalid update_resources job payload: {err}"))?;

    validate_instance_name(&payload.name).map_err(|err| err.to_string())?;
    if let Some(port) = payload.host_port {
        validate_host_port(port)
            .map_err(|err| format!("invalid update_resources host_port: {err}"))?;
    }

    let expected_instance_id = InstanceId::deterministic(config.node_id, &payload.name);
    if payload.instance_id != expected_instance_id {
        return Err(format!(
            "update_resources payload instance_id '{}' does not match expected '{}'",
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

    let live_spec = UpdateContainerResourcesSpec {
        memory_bytes: payload.memory_bytes,
        cpus: payload.cpus,
        shm_bytes: payload.shm_bytes,
        pids_limit: payload.pids_limit,
    };

    if !live_spec.is_empty() {
        runtime
            .update_container_resources(&payload.name, expected_instance_id.as_str(), &live_spec)
            .await
            .map_err(|err| err.to_string())?;
    } else if payload.disk_bytes.is_some() {
        let existing = runtime
            .inspect_container(&payload.name)
            .await
            .map_err(|err| err.to_string())?;
        verify_managed_labels(&existing, expected_instance_id.as_str())
            .map_err(|err| err.to_string())?;
    } else {
        return Err(
            "update_resources job payload must specify at least one resource limit".to_owned(),
        );
    }

    Ok(serde_json::json!({
        "action": "update_resources",
        "name": payload.name,
        "applied_live": !live_spec.is_empty(),
        "target_revision": payload.target_revision,
    }))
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
            agent_secret: None,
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
            public_url: None,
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
            webapp: None,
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
            public_url: None,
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
            webapp: None,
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
            public_url: None,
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
            public_url: None,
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

    #[test]
    fn parses_hermes_version_output_truthfully() {
        assert_eq!(
            parse_hermes_version_output("hermes 0.9.4\n"),
            Some("0.9.4".to_owned())
        );
        assert_eq!(
            parse_hermes_version_output("hermes-agent v1.2.3 (commit abcdef)\n"),
            Some("1.2.3".to_owned())
        );
        assert_eq!(parse_hermes_version_output("   \n  "), None);
    }

    #[tokio::test]
    async fn create_provisions_webapp_via_exec_and_rolls_back_on_exec_failure() {
        use backplane_platform::ExecOutput;

        let temp = tempfile::tempdir().expect("temp data root");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-web-rb");
        let cfg = test_config(node_id, temp.path().join("instances"));

        let platform = FakePlatform::with_containers(Vec::new());
        let rt = platform.fake_runtime();
        rt.set_exec_handler(|_target, spec| {
            if spec.cmd.iter().any(|arg| arg == "password") {
                return Ok(ExecOutput {
                    exit_code: 1,
                    stdout: String::new(),
                    stderr: "failed writing password hash".to_owned(),
                });
            }
            Ok(ExecOutput {
                exit_code: 0,
                stdout: String::new(),
                stderr: String::new(),
            })
        });

        let spec = InstanceSpec {
            name: "hermes-web-rb".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            host_port: 19270,
            profile: InstanceProfile::Desktop,
            public_url: Some("https://rb.example.com".to_owned()),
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
            webapp: Some(WebappProvisioning {
                username: "ops".to_owned(),
                password: "super-secret-one-time-pass".to_owned(),
                public_url: Some("https://rb.example.com".to_owned()),
            }),
        })
        .expect("serialize create payload");

        let job = AgentJob {
            id: "job-web-rb".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        };

        let res = execute_job_with_readiness(rt.as_ref(), &cfg, &job, fast_readiness()).await;
        assert_eq!(res.status, JobResultStatus::Failed);
        let err_text = res.error.as_deref().unwrap_or("");
        assert!(err_text.contains("webapp password"), "err={err_text}");
        assert!(err_text.contains("rolled back"), "err={err_text}");
        assert!(
            !err_text.contains("super-secret-one-time-pass"),
            "password must never appear in error output"
        );
        assert!(matches!(
            rt.inspect_container("hermes-web-rb").await,
            Err(PlatformError::NotFound { .. })
        ));

        let exec_calls = rt.exec_calls();
        assert_eq!(exec_calls.len(), 5);
        assert_eq!(
            exec_calls[0].cmd,
            vec![
                "/opt/hermes/.venv/bin/python",
                "-c",
                "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
                "config",
                "set",
                "webapp.enabled",
                "true"
            ]
        );
        assert_eq!(exec_calls[0].user.as_deref(), Some("hermes"));
        assert_eq!(
            exec_calls[1].cmd,
            vec![
                "/opt/hermes/.venv/bin/python",
                "-c",
                "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
                "config",
                "set",
                "webapp.host",
                "0.0.0.0"
            ]
        );
        assert_eq!(
            exec_calls[2].cmd,
            vec![
                "/opt/hermes/.venv/bin/python",
                "-c",
                "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
                "config",
                "set",
                "webapp.port",
                "9120"
            ]
        );
        assert_eq!(
            exec_calls[3].cmd,
            vec![
                "/opt/hermes/.venv/bin/python",
                "-c",
                "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
                "config",
                "set",
                "webapp.public_url",
                "https://rb.example.com"
            ]
        );
        assert_eq!(
            exec_calls[4].cmd,
            vec![
                "/opt/hermes/.venv/bin/python",
                "-c",
                "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
                "webapp",
                "password",
                "--username",
                "ops",
                "--password-stdin"
            ]
        );
        assert!(exec_calls[4].has_stdin);
        assert_eq!(
            rt.exec_stdins()[4].as_deref(),
            Some(b"super-secret-one-time-pass\n".as_slice())
        );
    }

    #[tokio::test]
    async fn update_resources_job_succeeds_for_live_limits_and_fails_on_shm_or_unmanaged() {
        let temp = tempfile::tempdir().expect("temp data root");
        let node_id = Uuid::new_v4();
        let managed_id = InstanceId::deterministic(node_id, "hermes-res");
        let unmanaged_id = InstanceId::deterministic(node_id, "hermes-unm");
        let cfg = test_config(node_id, temp.path().join("instances"));

        let platform = FakePlatform::with_containers(vec![
            RuntimeContainer {
                id: "cid-res".to_owned(),
                name: "hermes-res".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
                state: "running".to_owned(),
                status_text: Some("Up 5m".to_owned()),
                health: None,
                ports: Vec::new(),
                labels: BTreeMap::from([
                    (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                    (LABEL_INSTANCE_ID.to_owned(), managed_id.as_str().to_owned()),
                    (LABEL_NODE_ID.to_owned(), node_id.to_string()),
                ]),
                restart_count: None,
                version: None,
                image_digest: None,
                image_created_at: None,
            },
            RuntimeContainer {
                id: "cid-unm".to_owned(),
                name: "hermes-unm".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
                state: "running".to_owned(),
                status_text: Some("Up 5m".to_owned()),
                health: None,
                ports: Vec::new(),
                labels: BTreeMap::new(),
                restart_count: None,
                version: None,
                image_digest: None,
                image_created_at: None,
            },
        ]);
        let rt = platform.fake_runtime();

        // 1. Live memory/cpu/pids update succeeds.
        let ok_job = AgentJob {
            id: "job-res-ok".to_owned(),
            kind: JobKind::UpdateResources,
            node_id,
            instance_id: Some(managed_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&UpdateResourcesJobPayload {
                instance_id: managed_id.clone(),
                name: "hermes-res".to_owned(),
                host_port: Some(19280),
                memory_bytes: Some(6 * 1024 * 1024 * 1024),
                cpus: Some(3.0),
                shm_bytes: None,
                pids_limit: Some(1024),
                disk_bytes: None,
                target_revision: 2,
            })
            .expect("serialize update resources"),
        };
        let ok_res = execute_job_with_readiness(rt.as_ref(), &cfg, &ok_job, fast_readiness()).await;
        assert_eq!(ok_res.status, JobResultStatus::Succeeded);
        assert!(matches!(
            rt.calls().last(),
            Some(FakeRuntimeCall::UpdateResources { target, spec, .. })
                if target == "hermes-res"
                    && spec.memory_bytes == Some(6 * 1024 * 1024 * 1024)
                    && spec.cpus == Some(3.0)
                    && spec.pids_limit == Some(1024)
        ));

        // 2. shm_bytes change returns explicit unsupported error requiring recreate.
        let shm_job = AgentJob {
            id: "job-res-shm".to_owned(),
            kind: JobKind::UpdateResources,
            node_id,
            instance_id: Some(managed_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&UpdateResourcesJobPayload {
                instance_id: managed_id,
                name: "hermes-res".to_owned(),
                host_port: Some(19280),
                memory_bytes: None,
                cpus: None,
                shm_bytes: Some(1024 * 1024 * 1024),
                pids_limit: None,
                disk_bytes: None,
                target_revision: 3,
            })
            .expect("serialize shm update"),
        };
        let shm_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &shm_job, fast_readiness()).await;
        assert_eq!(shm_res.status, JobResultStatus::Failed);
        assert!(
            shm_res
                .error
                .as_deref()
                .unwrap_or("")
                .contains("recreating the container")
        );

        // 3. Unmanaged container rejected.
        let unm_job = AgentJob {
            id: "job-res-unm".to_owned(),
            kind: JobKind::UpdateResources,
            node_id,
            instance_id: Some(unmanaged_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&UpdateResourcesJobPayload {
                instance_id: unmanaged_id,
                name: "hermes-unm".to_owned(),
                host_port: None,
                memory_bytes: Some(2 * 1024 * 1024 * 1024),
                cpus: None,
                shm_bytes: None,
                pids_limit: None,
                disk_bytes: None,
                target_revision: 2,
            })
            .expect("serialize unm update"),
        };
        let unm_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &unm_job, fast_readiness()).await;
        assert_eq!(unm_res.status, JobResultStatus::Failed);
        assert!(
            unm_res
                .error
                .as_deref()
                .unwrap_or("")
                .contains("not managed")
        );
    }

    #[tokio::test]
    async fn export_prefers_in_container_python_zip_and_falls_back_to_host_on_failure() {
        use backplane_platform::ExecOutput;

        let temp = tempfile::tempdir().expect("temp workspace");
        let data_root = temp.path().join("data/instances");
        let archive_root = temp.path().join("data/archives");
        let node_id = Uuid::new_v4();
        let instance_id = InstanceId::deterministic(node_id, "hermes-pyzip");

        let inst_data = data_root.join("hermes-pyzip");
        fs::create_dir_all(&inst_data).expect("create data dir");
        fs::write(inst_data.join(".env"), b"API_KEY=from-container\n").expect("write .env");

        let mut cfg = test_config(node_id, data_root);
        cfg.archive_root = Some(archive_root);

        let platform = FakePlatform::with_containers(vec![RuntimeContainer {
            id: "cid-pyzip".to_owned(),
            name: "hermes-pyzip".to_owned(),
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
        }]);
        let rt = platform.fake_runtime();

        let inst_data_handler = inst_data.clone();
        rt.set_exec_handler(move |_target, spec| {
            if spec.cmd.first().map(String::as_str) == Some("python3") {
                assert_eq!(spec.cmd.get(1).map(String::as_str), Some("-c"));
                assert_eq!(spec.cmd.get(3).map(String::as_str), Some("/opt/data"));
                let container_dst = spec.cmd.get(4).expect("container dst path");
                let file_name = Path::new(container_dst)
                    .file_name()
                    .expect("temp file name");
                let host_staged = inst_data_handler.join(file_name);
                // Write a real ZIP containing .env to the staged path.
                let file = fs::File::create(&host_staged).expect("create staged zip");
                let mut z = zip::ZipWriter::new(file);
                z.start_file(".env", zip::write::SimpleFileOptions::default())
                    .expect("start .env");
                io::Write::write_all(&mut z, b"API_KEY=from-container\n").expect("write .env");
                z.finish().expect("finish staged zip");
                return Ok(ExecOutput {
                    exit_code: 0,
                    stdout: r#"{"skipped_unreadable":0}"#.to_owned(),
                    stderr: String::new(),
                });
            }
            Ok(ExecOutput {
                exit_code: 0,
                stdout: String::new(),
                stderr: String::new(),
            })
        });

        let export_job = AgentJob {
            id: "job-pyzip-1".to_owned(),
            kind: JobKind::ExportInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: instance_id.clone(),
                name: "hermes-pyzip".to_owned(),
                host_port: None,
                data_dir: None,
                delete_data: false,
            })
            .expect("serialize export payload"),
        };

        let res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &export_job, fast_readiness()).await;
        assert_eq!(res.status, JobResultStatus::Succeeded);
        let artifact: ArchiveArtifactResult =
            serde_json::from_value(res.result.expect("result JSON")).expect("decode artifact");
        assert!(!artifact.partial);
        assert_eq!(artifact.skipped_unreadable, 0);
        let zip_file = fs::File::open(&artifact.archive_path).expect("open finalized zip");
        let mut archive = zip::ZipArchive::new(zip_file).expect("parse finalized zip");
        assert!(
            archive.by_name(".env").is_ok(),
            ".env must be present in archive"
        );

        // Staged temp zip inside data_dir must be cleaned up.
        let leftover_tmp: Vec<_> = fs::read_dir(&inst_data)
            .expect("read data dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmp.is_empty(), "staged temp zip must be removed");

        // When exec fails, export falls back cleanly to host zip.
        rt.set_exec_failure(Some("exec unavailable".to_owned()));
        let fallback_res =
            execute_job_with_readiness(rt.as_ref(), &cfg, &export_job, fast_readiness()).await;
        assert_eq!(fallback_res.status, JobResultStatus::Succeeded);
    }
}
