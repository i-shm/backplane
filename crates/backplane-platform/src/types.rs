//! Platform endpoints, capabilities, paths, host facts, and service/ingress descriptors.

use std::collections::BTreeMap;
use std::path::PathBuf;

use backplane_domain::{HealthStatus, PortMapping, RuntimeKind};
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
}
