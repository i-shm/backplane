//! Typed lifecycle job validation, safe data directory resolution, and execution.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use backplane_domain::{
    AgentJob, CreateInstanceJobPayload, InstanceActionJobPayload, InstanceId, JobKind,
    JobResultRequest, JobResultStatus, LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE,
    LABEL_NODE_ID, validate_instance_name,
};
use backplane_platform::{
    ContainerRuntime, CreateContainerSpec, PlatformError, verify_managed_labels,
};

use crate::config::AgentConfig;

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

/// Executes a single typed [`AgentJob`] against `runtime` and produces a terminal [`JobResultRequest`].
///
/// Enforces node identity, typed payload validation, data-root containment, and managed-label
/// guards. Never invokes a shell and never panics on bad payloads or runtime failures.
pub async fn execute_job(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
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
        JobKind::CreateInstance => execute_create_instance(runtime, config, job).await,
        JobKind::StartInstance => execute_start_instance(runtime, job).await,
        JobKind::StopInstance => execute_stop_instance(runtime, job).await,
        JobKind::RestartInstance => execute_restart_instance(runtime, job).await,
        JobKind::DeleteInstance => execute_delete_instance(runtime, job).await,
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

async fn execute_create_instance(
    runtime: &dyn ContainerRuntime,
    config: &AgentConfig,
    job: &AgentJob,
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
            return Ok(serde_json::json!({
                "container_id": existing.id,
                "created": false,
                "started": true,
                "data_dir": data_dir.display().to_string(),
            }));
        }
        Err(PlatformError::NotFound { .. }) => {}
        Err(err) => return Err(err.to_string()),
    }

    let labels = BTreeMap::from([
        (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
        (
            LABEL_INSTANCE_ID.to_owned(),
            expected_instance_id.as_str().to_owned(),
        ),
        (LABEL_NODE_ID.to_owned(), config.node_id.to_string()),
    ]);

    let create_spec = CreateContainerSpec {
        name: payload.spec.name.clone(),
        image: payload.spec.image,
        labels,
        env: payload.spec.env,
        host_port: payload.spec.host_port,
        data_dir: data_dir.clone(),
        memory_bytes: payload.spec.memory_bytes,
        cpus: payload.spec.cpus,
        shm_bytes: payload.spec.shm_bytes,
    };

    let container_id = runtime
        .create_container(&create_spec)
        .await
        .map_err(|err| err.to_string())?;

    runtime
        .start_container(&create_spec.name, expected_instance_id.as_str())
        .await
        .map_err(|err| err.to_string())?;

    Ok(serde_json::json!({
        "container_id": container_id,
        "created": true,
        "started": true,
        "data_dir": data_dir.display().to_string(),
    }))
}

fn parse_action_payload(job: &AgentJob) -> Result<InstanceActionJobPayload, String> {
    let payload: InstanceActionJobPayload = serde_json::from_str(&job.payload_json)
        .map_err(|err| format!("invalid {} job payload: {err}", job.kind))?;

    if payload.name.trim().is_empty() {
        return Err("action payload container name must not be empty".to_owned());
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
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    runtime
        .start_container(&payload.name, payload.instance_id.as_str())
        .await
        .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "action": "start",
        "name": payload.name,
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
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    runtime
        .restart_container(&payload.name, payload.instance_id.as_str())
        .await
        .map_err(|err| err.to_string())?;
    Ok(serde_json::json!({
        "action": "restart",
        "name": payload.name,
    }))
}

async fn execute_delete_instance(
    runtime: &dyn ContainerRuntime,
    job: &AgentJob,
) -> Result<serde_json::Value, String> {
    let payload = parse_action_payload(job)?;
    match runtime
        .remove_container(&payload.name, payload.instance_id.as_str(), true)
        .await
    {
        Ok(()) => Ok(serde_json::json!({
            "action": "delete",
            "name": payload.name,
            "already_absent": false,
        })),
        Err(PlatformError::NotFound { .. }) => Ok(serde_json::json!({
            "action": "delete",
            "name": payload.name,
            "already_absent": true,
        })),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
