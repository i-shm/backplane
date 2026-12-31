//! Platform endpoints, capabilities, paths, host facts, and service/ingress descriptors.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, PathBuf};

use backplane_domain::{
    HealthStatus, LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID,
    NodeHardware, PortMapping, RuntimeKind, validate_host_port, validate_instance_name,
};
use serde::{Deserialize, Serialize};

use crate::error::PlatformError;
use crate::{ContainerRuntime, IngressConnector, ServiceManager};

/// Transport endpoint for talking to a Podman REST API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeEndpoint {
    /// Local Unix domain socket (Linux rootless Podman or macOS Podman machine socket).
    UnixSocket(PathBuf),
    /// Windows named pipe endpoint.
    NamedPipe(String),
    /// Remote Podman TCP+TLS endpoint.
    TcpTls {
        /// Remote hostname or IP address.
        host: String,
        /// Remote TCP port.
        port: u16,
    },
    /// Remote Podman over SSH target.
    Ssh {
        /// SSH connection target (for example `user@host`).
        target: String,
    },
}

/// Explicit feature support flags for a [`ContainerRuntime`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeCapabilities {
    /// Supports listing containers.
    pub list_containers: bool,
    /// Supports inspecting a single container.
    pub inspect_container: bool,
    /// Supports mutating container lifecycle operations (Phase 2+).
    pub lifecycle: bool,
    /// Supports streaming container logs (Phase 2+).
    pub logs: bool,
    /// Supports isolated per-instance volumes.
    pub volumes: bool,
    /// Supports CPU/memory resource quotas.
    pub quotas: bool,
}

impl RuntimeCapabilities {
    /// Capabilities for a Phase 1 read-only Podman discovery adapter.
    #[must_use]
    pub const fn read_only_podman() -> Self {
        Self {
            list_containers: true,
            inspect_container: true,
            lifecycle: false,
            logs: false,
            volumes: false,
            quotas: false,
        }
    }

    /// Capabilities for a Podman adapter supporting managed container lifecycle operations.
    #[must_use]
    pub const fn podman_lifecycle() -> Self {
        Self {
            list_containers: true,
            inspect_container: true,
            lifecycle: true,
            logs: false,
            volumes: true,
            quotas: true,
        }
    }

    /// Capabilities for a descriptor-only stub runtime.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            list_containers: false,
            inspect_container: false,
            lifecycle: false,
            logs: false,
            volumes: false,
            quotas: false,
        }
    }
}

/// Version metadata reported by a container runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeVersion {
    /// Runtime semantic version string.
    pub version: String,
    /// Optional REST API version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    /// Optional target OS/architecture reported by the runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_arch: Option<String>,
}

/// Container metadata discovered from a [`ContainerRuntime`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeContainer {
    /// Container runtime identifier.
    pub id: String,
    /// Container name (without leading slash).
    pub name: String,
    /// Container image reference.
    pub image: String,
    /// Raw runtime state string (for example `running`, `exited`, `created`).
    pub state: String,
    /// Optional human-readable status text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    /// Optional container health check status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthStatus>,
    /// Published container ports.
    #[serde(default)]
    pub ports: Vec<PortMapping>,
    /// Container labels.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Number of runtime-triggered restarts reported on container inspect, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_count: Option<u32>,
    /// Optional Hermes/image semantic version derived from container/image labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Optional OCI image digest (for example `sha256:...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_digest: Option<String>,
    /// Optional OCI image creation timestamp string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_created_at: Option<String>,
}

/// Typed specification for creating a Backplane-managed container.
///
/// Callers must supply an explicit non-empty [`Self::command`] vector so container runtimes
/// serialize `"Cmd"` explicitly instead of relying on image defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateContainerSpec {
    /// Container name (`[a-z0-9][a-z0-9-]{0,30}`).
    pub name: String,
    /// Container image reference.
    pub image: String,
    /// Explicit container command arguments serialized into Podman's `"Cmd"` field.
    pub command: Vec<String>,
    /// Container labels (must include `backplane.managed=true`, `backplane.instance-id`, and `backplane.node-id`).
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Container environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Host TCP port bound on `127.0.0.1` and forwarded to container port `9120/tcp`.
    pub host_port: u16,
    /// Absolute host directory mounted into the container at `/opt/data`.
    pub data_dir: PathBuf,
    /// Optional container memory limit in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional container CPU quota in fractional cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional `/dev/shm` size limit in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional container PID limit (`PidsLimit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
}

/// Specification for executing a command inside a Backplane-managed container via runtime exec.
///
/// [`Self::stdin`] is redacted in [`fmt::Debug`] so credentials piped over stdin are never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct ExecSpec {
    /// Command and arguments passed directly as an argv array (no shell interpolation).
    pub cmd: Vec<String>,
    /// Optional container user (for example `"hermes"`).
    pub user: Option<String>,
    /// Optional bytes written to the process standard input before closing stdin.
    pub stdin: Option<Vec<u8>>,
}

impl fmt::Debug for ExecSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecSpec")
            .field("cmd", &self.cmd)
            .field("user", &self.user)
            .field("stdin", &self.stdin.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Captured exit status and standard streams from a completed container exec invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecOutput {
    /// Process exit code reported by the container runtime.
    pub exit_code: i64,
    /// Captured standard output decoded as UTF-8 (lossy).
    pub stdout: String,
    /// Captured standard error decoded as UTF-8 (lossy).
    pub stderr: String,
}

/// Typed live resource update specification applied to an existing Backplane-managed container.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateContainerResourcesSpec {
    /// Optional updated container memory limit in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional updated container CPU quota in fractional cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional requested `/dev/shm` size limit change in bytes (unsupported live; requires recreate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional updated container PID limit (`PidsLimit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
}

impl UpdateContainerResourcesSpec {
    /// Returns `true` when no resource field was supplied.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.memory_bytes.is_none()
            && self.cpus.is_none()
            && self.shm_bytes.is_none()
            && self.pids_limit.is_none()
    }
}

/// Enforces the Backplane managed-container safety boundary before mutating any container.
///
/// Requires `backplane.managed=true` and an exact match on `backplane.instance-id`.
///
/// # Errors
/// Returns [`PlatformError::UnmanagedContainer`] if either ownership label is missing or mismatched.
pub fn verify_managed_labels(
    container: &RuntimeContainer,
    expected_instance_id: &str,
) -> Result<(), PlatformError> {
    let is_managed =
        container.labels.get(LABEL_MANAGED).map(String::as_str) == Some(LABEL_MANAGED_TRUE);
    if !is_managed {
        return Err(PlatformError::UnmanagedContainer {
            target: container.name.clone(),
            reason: format!(
                "missing or invalid label '{LABEL_MANAGED}' (expected '{LABEL_MANAGED_TRUE}')"
            ),
        });
    }

    let actual_instance_id = container.labels.get(LABEL_INSTANCE_ID).map(String::as_str);
    if actual_instance_id != Some(expected_instance_id) {
        return Err(PlatformError::UnmanagedContainer {
            target: container.name.clone(),
            reason: format!(
                "label '{LABEL_INSTANCE_ID}' mismatch: expected '{expected_instance_id}', found {actual_instance_id:?}"
            ),
        });
    }

    Ok(())
}

/// Validates that a container command slice is non-empty and contains only valid arguments.
///
/// # Errors
/// Returns [`PlatformError::InvalidSpec`] when `command` is empty or contains a blank or
/// NUL-containing argument.
pub(crate) fn validate_container_command(command: &[String]) -> Result<(), PlatformError> {
    if command.is_empty() {
        return Err(PlatformError::InvalidSpec {
            reason: "command must not be empty".to_owned(),
        });
    }
    if command
        .iter()
        .any(|arg| arg.trim().is_empty() || arg.contains('\0'))
    {
        return Err(PlatformError::InvalidSpec {
            reason: "command arguments must be non-empty and contain no NUL bytes".to_owned(),
        });
    }
    Ok(())
}

/// Validates a [`CreateContainerSpec`] before sending it to a container runtime.
///
/// # Errors
/// Returns [`PlatformError::InvalidSpec`] when required command, labels, ports, limits, or paths are invalid.
pub fn validate_create_container_spec(spec: &CreateContainerSpec) -> Result<(), PlatformError> {
    validate_instance_name(&spec.name).map_err(|err| PlatformError::InvalidSpec {
        reason: err.to_string(),
    })?;

    if spec.image.trim().is_empty() || spec.image.chars().any(char::is_whitespace) {
        return Err(PlatformError::InvalidSpec {
            reason: "image must be non-empty and contain no whitespace".to_owned(),
        });
    }

    validate_container_command(&spec.command)?;

    validate_host_port(spec.host_port).map_err(|err| PlatformError::InvalidSpec {
        reason: err.to_string(),
    })?;

    if !spec.data_dir.is_absolute() {
        return Err(PlatformError::InvalidSpec {
            reason: format!(
                "data_dir '{}' must be an absolute path",
                spec.data_dir.display()
            ),
        });
    }
    if spec
        .data_dir
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(PlatformError::InvalidSpec {
            reason: "data_dir must not contain '..' path components".to_owned(),
        });
    }

    if spec.labels.get(LABEL_MANAGED).map(String::as_str) != Some(LABEL_MANAGED_TRUE) {
        return Err(PlatformError::InvalidSpec {
            reason: format!("create spec must set label {LABEL_MANAGED}={LABEL_MANAGED_TRUE}"),
        });
    }

    if !spec
        .labels
        .get(LABEL_INSTANCE_ID)
        .is_some_and(|v| !v.trim().is_empty())
    {
        return Err(PlatformError::InvalidSpec {
            reason: format!("create spec must set non-empty label {LABEL_INSTANCE_ID}"),
        });
    }

    if !spec
        .labels
        .get(LABEL_NODE_ID)
        .is_some_and(|v| !v.trim().is_empty())
    {
        return Err(PlatformError::InvalidSpec {
            reason: format!("create spec must set non-empty label {LABEL_NODE_ID}"),
        });
    }

    if spec.memory_bytes == Some(0) {
        return Err(PlatformError::InvalidSpec {
            reason: "memory_bytes must be greater than zero".to_owned(),
        });
    }

    if spec
        .cpus
        .is_some_and(|cpus| !cpus.is_finite() || cpus <= 0.0)
    {
        return Err(PlatformError::InvalidSpec {
            reason: "cpus must be finite and greater than zero".to_owned(),
        });
    }

    if spec.shm_bytes == Some(0) {
        return Err(PlatformError::InvalidSpec {
            reason: "shm_bytes must be greater than zero".to_owned(),
        });
    }

    if spec.pids_limit.is_some_and(|pids| pids <= 0) {
        return Err(PlatformError::InvalidSpec {
            reason: "pids_limit must be greater than zero".to_owned(),
        });
    }

    Ok(())
}

/// Validates an [`ExecSpec`] before creating a container exec session.
///
/// # Errors
/// Returns [`PlatformError::InvalidSpec`] when `cmd` is empty, contains a NUL byte, or `user` is
/// blank or contains whitespace/control characters.
pub fn validate_exec_spec(spec: &ExecSpec) -> Result<(), PlatformError> {
    if spec.cmd.is_empty() {
        return Err(PlatformError::InvalidSpec {
            reason: "exec command must not be empty".to_owned(),
        });
    }
    if spec.cmd[0].trim().is_empty() {
        return Err(PlatformError::InvalidSpec {
            reason: "exec binary argument must not be empty".to_owned(),
        });
    }
    if spec.cmd.iter().any(|arg| arg.contains('\0')) {
        return Err(PlatformError::InvalidSpec {
            reason: "exec command arguments must not contain NUL bytes".to_owned(),
        });
    }
    if let Some(user) = &spec.user {
        let trimmed = user.trim();
        if trimmed.is_empty()
            || trimmed
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '\0')
        {
            return Err(PlatformError::InvalidSpec {
                reason: "exec user must be non-empty and contain no whitespace or control bytes"
                    .to_owned(),
            });
        }
    }
    Ok(())
}

/// Validates an [`UpdateContainerResourcesSpec`] before applying live resource limits.
///
/// # Errors
/// Returns [`PlatformError::InvalidSpec`] if no fields are supplied or any supplied limit is invalid.
pub fn validate_update_container_resources_spec(
    spec: &UpdateContainerResourcesSpec,
) -> Result<(), PlatformError> {
    if spec.is_empty() {
        return Err(PlatformError::InvalidSpec {
            reason: "at least one resource limit must be specified for live update".to_owned(),
        });
    }
    if spec.memory_bytes == Some(0) {
        return Err(PlatformError::InvalidSpec {
            reason: "memory_bytes must be greater than zero".to_owned(),
        });
    }
    if spec
        .cpus
        .is_some_and(|cpus| !cpus.is_finite() || cpus <= 0.0)
    {
        return Err(PlatformError::InvalidSpec {
            reason: "cpus must be finite and greater than zero".to_owned(),
        });
    }
    if spec.shm_bytes == Some(0) {
        return Err(PlatformError::InvalidSpec {
            reason: "shm_bytes must be greater than zero".to_owned(),
        });
    }
    if spec.pids_limit.is_some_and(|pids| pids <= 0) {
        return Err(PlatformError::InvalidSpec {
            reason: "pids_limit must be greater than zero".to_owned(),
        });
    }
    Ok(())
}

/// Host hardware and identity facts probed by [`crate::SystemProbe`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostFacts {
    /// Hostname discovered from the operating system.
    pub hostname: String,
    /// Logical CPU count available to the host.
    pub cpu_count: u32,
    /// Total physical memory in bytes.
    pub memory_total_bytes: u64,
    /// Available disk bytes if probed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_available_bytes: Option<u64>,
    /// Static host hardware, OS, disk, and GPU inventory.
    #[serde(default)]
    pub hardware: NodeHardware,
}

/// Platform-conventional directory layout and runtime endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformPaths {
    /// Configuration directory.
    pub config_dir: PathBuf,
    /// Persistent application data directory.
    pub data_dir: PathBuf,
    /// Logs and transient state directory.
    pub state_dir: PathBuf,
    /// Runtime socket/PID directory.
    pub runtime_dir: PathBuf,
    /// Default or overridden container runtime endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_endpoint: Option<RuntimeEndpoint>,
}

/// Specification for installing a host service unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceSpec {
    /// Service unit name.
    pub name: String,
    /// Absolute executable path.
    pub executable: PathBuf,
    /// Command-line arguments passed to the service binary.
    #[serde(default)]
    pub args: Vec<String>,
}

/// Observed state of a managed host service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceStatus {
    /// Service is installed and active.
    Running,
    /// Service is installed but not running.
    Stopped,
    /// Service is not installed.
    NotInstalled,
    /// Service status could not be determined.
    Unknown,
}

/// Specification for configuring a local ingress connector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngressSpec {
    /// Target connector configuration file path.
    pub config_path: PathBuf,
    /// Logical tunnel name or identifier.
    pub tunnel_id: String,
}

/// Observed state of the local ingress connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngressStatus {
    /// Connector is healthy and connected.
    Connected,
    /// Connector is configured but disconnected.
    Disconnected,
    /// Connector is not configured on this host.
    NotConfigured,
    /// Connector status is unknown.
    Unknown,
}

/// Runtime adapter returned by Tier 2 or unsupported platforms that fail closed without faking success.
#[derive(Debug, Clone)]
pub(crate) struct UnsupportedRuntime {
    kind: RuntimeKind,
    endpoint: Option<RuntimeEndpoint>,
    reason: String,
}

impl UnsupportedRuntime {
    pub(crate) fn new(
        kind: RuntimeKind,
        endpoint: Option<RuntimeEndpoint>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            endpoint,
            reason: reason.into(),
        }
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for UnsupportedRuntime {
    fn kind(&self) -> RuntimeKind {
        self.kind
    }

    fn endpoint(&self) -> Option<&RuntimeEndpoint> {
        self.endpoint.as_ref()
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities::none()
    }

    async fn version(&self) -> Result<RuntimeVersion, PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.version".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.list_containers".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn inspect_container(&self, _id: &str) -> Result<RuntimeContainer, PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.inspect_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn create_container(&self, _spec: &CreateContainerSpec) -> Result<String, PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.create_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn start_container(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.start_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn stop_container(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.stop_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn restart_container(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.restart_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn remove_container(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
        _force: bool,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.remove_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn rename_container(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
        _new_name: &str,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.rename_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn exec_in_container(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
        _spec: &ExecSpec,
    ) -> Result<ExecOutput, PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.exec_in_container".to_owned(),
            reason: self.reason.clone(),
        })
    }

    async fn update_container_resources(
        &self,
        _name_or_id: &str,
        _expected_instance_id: &str,
        _spec: &UpdateContainerResourcesSpec,
    ) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "runtime.update_container_resources".to_owned(),
            reason: self.reason.clone(),
        })
    }
}

/// Read-only Phase 1 service manager descriptor that reports clear unsupported errors for mutations.
#[derive(Debug, Clone)]
pub(crate) struct StubServiceManager {
    name: String,
    reason: String,
}

impl StubServiceManager {
    pub(crate) fn new(name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            reason: reason.into(),
        }
    }
}

impl ServiceManager for StubServiceManager {
    fn name(&self) -> &str {
        &self.name
    }

    fn install_agent_service(&self, _spec: &ServiceSpec) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "service_manager.install_agent_service".to_owned(),
            reason: self.reason.clone(),
        })
    }

    fn status(&self, _name: &str) -> Result<ServiceStatus, PlatformError> {
        Ok(ServiceStatus::Unknown)
    }

    fn restart(&self, _name: &str) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "service_manager.restart".to_owned(),
            reason: self.reason.clone(),
        })
    }
}

/// Read-only Phase 1 ingress connector descriptor.
#[derive(Debug, Clone)]
pub(crate) struct StubIngressConnector {
    kind: String,
    reason: String,
}

impl StubIngressConnector {
    pub(crate) fn new(kind: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            reason: reason.into(),
        }
    }
}

impl IngressConnector for StubIngressConnector {
    fn kind(&self) -> &str {
        &self.kind
    }

    fn ensure_config(&self, _spec: &IngressSpec) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedOperation {
            operation: "ingress.ensure_config".to_owned(),
            reason: self.reason.clone(),
        })
    }

    fn status(&self) -> Result<IngressStatus, PlatformError> {
        Ok(IngressStatus::NotConfigured)
    }
}

/// Fallback logical CPU count safe on all operating systems.
#[must_use]
pub(crate) fn default_cpu_count() -> u32 {
    std::thread::available_parallelism()
        .ok()
        .and_then(|count| u32::try_from(count.get()).ok())
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_endpoint_variants_roundtrip_json() {
        let endpoints = [
            RuntimeEndpoint::UnixSocket(PathBuf::from("/run/user/1000/podman/podman.sock")),
            RuntimeEndpoint::NamedPipe(r"\\.\pipe\podman-machine-default".to_owned()),
            RuntimeEndpoint::TcpTls {
                host: "podman.internal".to_owned(),
                port: 2376,
            },
            RuntimeEndpoint::Ssh {
                target: "podman@10.0.0.5".to_owned(),
            },
        ];

        for endpoint in endpoints {
            let json = serde_json::to_string(&endpoint).expect("serialize RuntimeEndpoint");
            let decoded: RuntimeEndpoint =
                serde_json::from_str(&json).expect("deserialize RuntimeEndpoint");
            assert_eq!(decoded, endpoint);
        }
    }

    #[test]
    fn validate_create_container_spec_rejects_empty_or_blank_command() {
        let base_labels = BTreeMap::from([
            (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
            (LABEL_INSTANCE_ID.to_owned(), "node-1:hermes-a".to_owned()),
            (LABEL_NODE_ID.to_owned(), "node-1".to_owned()),
        ]);

        let mut spec = CreateContainerSpec {
            name: "hermes-a".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            command: vec!["gateway".to_owned(), "run".to_owned()],
            labels: base_labels,
            env: BTreeMap::new(),
            host_port: 19125,
            data_dir: PathBuf::from("/var/lib/backplane/instances/hermes-a"),
            memory_bytes: None,
            cpus: None,
            shm_bytes: None,
            pids_limit: Some(256),
        };
        assert!(validate_create_container_spec(&spec).is_ok());

        spec.pids_limit = Some(0);
        assert!(matches!(
            validate_create_container_spec(&spec),
            Err(PlatformError::InvalidSpec { .. })
        ));
        spec.pids_limit = None;

        spec.command = Vec::new();
        assert!(matches!(
            validate_create_container_spec(&spec),
            Err(PlatformError::InvalidSpec { .. })
        ));

        spec.command = vec!["gateway".to_owned(), "   ".to_owned()];
        assert!(matches!(
            validate_create_container_spec(&spec),
            Err(PlatformError::InvalidSpec { .. })
        ));

        spec.command = vec!["gateway\0run".to_owned()];
        assert!(matches!(
            validate_create_container_spec(&spec),
            Err(PlatformError::InvalidSpec { .. })
        ));
    }
}
