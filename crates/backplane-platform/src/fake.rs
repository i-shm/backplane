//! Deterministic in-memory test doubles for [`crate::HostPlatform`] and [`crate::ContainerRuntime`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use backplane_domain::{OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};

use crate::error::PlatformError;
use crate::types::{
    HostFacts, IngressSpec, IngressStatus, PlatformPaths, RuntimeCapabilities, RuntimeContainer,
    RuntimeEndpoint, RuntimeVersion, ServiceSpec, ServiceStatus,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager, SystemProbe};

#[derive(Debug)]
struct FakeRuntimeState {
    version: RuntimeVersion,
    containers: Vec<RuntimeContainer>,
    failure_message: Option<String>,
}

/// Deterministic in-memory [`ContainerRuntime`] for unit and integration tests.
#[derive(Debug, Clone)]
pub struct FakeRuntime {
    kind: RuntimeKind,
    endpoint: RuntimeEndpoint,
    state: Arc<Mutex<FakeRuntimeState>>,
}

impl FakeRuntime {
    /// Creates a [`FakeRuntime`] pre-populated with `version` and `containers`.
    #[must_use]
    pub fn new(version: RuntimeVersion, containers: Vec<RuntimeContainer>) -> Self {
        Self {
            kind: RuntimeKind::PodmanRootless,
            endpoint: RuntimeEndpoint::UnixSocket(PathBuf::from("/fake/podman.sock")),
            state: Arc::new(Mutex::new(FakeRuntimeState {
                version,
                containers,
                failure_message: None,
            })),
        }
    }

    /// Replaces the container list returned by subsequent calls.
    pub fn set_containers(&self, containers: Vec<RuntimeContainer>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.containers = containers;
        }
    }

    /// Forces subsequent runtime calls to fail with a transport error (or clears it when `None`).
    pub fn set_failure(&self, message: Option<String>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.failure_message = message;
        }
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for FakeRuntime {
    fn kind(&self) -> RuntimeKind {
        self.kind
    }

    fn endpoint(&self) -> Option<&RuntimeEndpoint> {
        Some(&self.endpoint)
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities::read_only_podman()
    }

    async fn version(&self) -> Result<RuntimeVersion, PlatformError> {
        let guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        Ok(guard.version.clone())
    }

    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError> {
        let guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        Ok(guard.containers.clone())
    }

    async fn inspect_container(&self, id: &str) -> Result<RuntimeContainer, PlatformError> {
        let guard = self.state.lock().map_err(|_| PlatformError::Transport {
            message: "fake runtime lock poisoned".to_owned(),
        })?;
        if let Some(message) = &guard.failure_message {
            return Err(PlatformError::Transport {
                message: message.clone(),
            });
        }
        guard
            .containers
            .iter()
            .find(|c| c.id == id || c.name == id)
            .cloned()
            .ok_or_else(|| PlatformError::NotFound {
                resource: id.to_owned(),
            })
    }
}

/// Deterministic in-memory [`ServiceManager`].
#[derive(Debug, Clone)]
pub struct FakeServiceManager {
    name: String,
    status: ServiceStatus,
}

impl Default for FakeServiceManager {
    fn default() -> Self {
        Self {
            name: "fake-systemd".to_owned(),
            status: ServiceStatus::Running,
        }
    }
}

impl ServiceManager for FakeServiceManager {
    fn name(&self) -> &str {
        &self.name
    }

    fn install_agent_service(&self, _spec: &ServiceSpec) -> Result<(), PlatformError> {
        Ok(())
    }

    fn status(&self, _name: &str) -> Result<ServiceStatus, PlatformError> {
        Ok(self.status)
    }

    fn restart(&self, _name: &str) -> Result<(), PlatformError> {
        Ok(())
    }
}

/// Deterministic in-memory [`IngressConnector`].
#[derive(Debug, Clone)]
pub struct FakeIngressConnector {
    kind: String,
    status: IngressStatus,
}

impl Default for FakeIngressConnector {
    fn default() -> Self {
        Self {
            kind: "cloudflared".to_owned(),
            status: IngressStatus::Connected,
        }
    }
}

impl IngressConnector for FakeIngressConnector {
    fn kind(&self) -> &str {
        &self.kind
    }

    fn ensure_config(&self, _spec: &IngressSpec) -> Result<(), PlatformError> {
        Ok(())
    }

    fn status(&self) -> Result<IngressStatus, PlatformError> {
        Ok(self.status)
    }
}

/// Deterministic in-memory [`HostPlatform`] for OS-independent tests.
#[derive(Debug, Clone)]
pub struct FakePlatform {
    capabilities: PlatformCapabilities,
    paths: PlatformPaths,
    facts: HostFacts,
    runtime: Arc<FakeRuntime>,
    service_manager: Arc<FakeServiceManager>,
    ingress: Arc<FakeIngressConnector>,
}

impl FakePlatform {
    /// Creates a Tier 1 Linux-like fake platform with the given runtime containers.
    #[must_use]
    pub fn with_containers(containers: Vec<RuntimeContainer>) -> Self {
        let runtime = Arc::new(FakeRuntime::new(
            RuntimeVersion {
                version: "4.9.3".to_owned(),
                api_version: Some("4.0.0".to_owned()),
                os_arch: Some("linux/amd64".to_owned()),
            },
            containers,
        ));

        Self {
            capabilities: PlatformCapabilities {
                os: OsFamily::Linux,
                arch: "x86_64".to_owned(),
                tier: SupportTier::Tier1,
                runtime_kinds: vec![RuntimeKind::PodmanRootless],
                runtime_kind: Some(RuntimeKind::PodmanRootless),
                runtime_version: Some("4.9.3".to_owned()),
                service_manager: "systemd-user".to_owned(),
                ingress_kind: "cloudflared".to_owned(),
                supports_bot_screen: true,
                capabilities: vec![
                    "rootless_podman".to_owned(),
                    "unix_socket_api".to_owned(),
                    "container_discovery".to_owned(),
                ],
                limitations: Vec::new(),
            },
            paths: PlatformPaths {
                config_dir: PathBuf::from("/fake/config/backplane"),
                data_dir: PathBuf::from("/fake/data/backplane"),
                state_dir: PathBuf::from("/fake/state/backplane"),
                runtime_dir: PathBuf::from("/fake/run/backplane"),
                runtime_endpoint: Some(RuntimeEndpoint::UnixSocket(PathBuf::from(
                    "/fake/podman.sock",
                ))),
            },
            facts: HostFacts {
                hostname: "fake-node-01".to_owned(),
                cpu_count: 8,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                disk_available_bytes: Some(128 * 1024 * 1024 * 1024),
            },
            runtime,
            service_manager: Arc::new(FakeServiceManager::default()),
            ingress: Arc::new(FakeIngressConnector::default()),
        }
    }

    /// Returns a handle to the underlying [`FakeRuntime`] to mutate containers or inject errors.
    #[must_use]
    pub fn fake_runtime(&self) -> Arc<FakeRuntime> {
        self.runtime.clone()
    }

    /// Overrides the [`HostFacts`] returned by [`HostPlatform::probe`].
    #[must_use]
    pub fn with_facts(mut self, facts: HostFacts) -> Self {
        self.facts = facts;
        self
    }

    /// Overrides the [`PlatformCapabilities`] returned by [`HostPlatform::capabilities`].
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: PlatformCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }
}

impl SystemProbe for FakePlatform {
    fn host_facts(&self) -> Result<HostFacts, PlatformError> {
        Ok(self.facts.clone())
    }
}

impl HostPlatform for FakePlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        self.capabilities.clone()
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        self.host_facts()
    }

    fn runtime(&self) -> Arc<dyn ContainerRuntime> {
        self.runtime.clone()
    }

    fn service_manager(&self) -> Arc<dyn ServiceManager> {
        self.service_manager.clone()
    }

    fn ingress(&self) -> Arc<dyn IngressConnector> {
        self.ingress.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use backplane_domain::HealthStatus;

    use super::*;

    #[tokio::test]
    async fn fake_platform_serves_configured_containers_and_error_injection() {
        let container = RuntimeContainer {
            id: "cid-1".to_owned(),
            name: "hermes-alpha".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 5m (healthy)".to_owned()),
            health: Some(HealthStatus::Healthy),
            ports: Vec::new(),
            labels: BTreeMap::new(),
        };

        let platform = FakePlatform::with_containers(vec![container.clone()]);
        let list = platform
            .runtime()
            .list_containers()
            .await
            .expect("list fake containers");
        assert_eq!(list, vec![container]);

        let found = platform
            .runtime()
            .inspect_container("hermes-alpha")
            .await
            .expect("inspect by name");
        assert_eq!(found.id, "cid-1");

        let missing = platform.runtime().inspect_container("nope").await;
        assert!(matches!(missing, Err(PlatformError::NotFound { .. })));

        platform
            .fake_runtime()
            .set_failure(Some("simulated disconnect".to_owned()));
        let failed = platform.runtime().list_containers().await;
        assert!(matches!(failed, Err(PlatformError::Transport { .. })));
    }
}
