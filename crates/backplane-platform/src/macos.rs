//! Tier 1 macOS platform descriptor and path/launchd/Podman-machine adapter.

use std::path::PathBuf;
use std::sync::Arc;

use backplane_domain::{NodeHardware, OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};

use crate::error::PlatformError;
use crate::podman::PodmanRuntime;
use crate::types::{
    HostFacts, PlatformPaths, RuntimeEndpoint, StubIngressConnector, StubServiceManager,
    default_cpu_count,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager, SystemProbe};

/// macOS Tier 1 [`HostPlatform`] adapter (Podman machine Linux VM + `launchd` descriptor).
#[derive(Debug, Clone)]
pub struct MacosPlatform {
    paths: PlatformPaths,
    arch: String,
    runtime: Arc<PodmanRuntime>,
    service_manager: Arc<dyn ServiceManager>,
    ingress: Arc<dyn IngressConnector>,
}

impl MacosPlatform {
    /// Detects macOS paths and optional Podman machine socket from the process environment.
    #[must_use]
    pub fn detect(socket_override: Option<PathBuf>) -> Self {
        let env_socket = std::env::var_os("BACKPLANE_PODMAN_SOCKET").map(PathBuf::from);
        let home = std::env::var("HOME").ok();
        Self::from_home(home.as_deref(), socket_override.or(env_socket))
    }

    /// Constructs a [`MacosPlatform`] from an explicit home directory and optional socket override.
    #[must_use]
    pub fn from_home(home_dir: Option<&str>, socket_override: Option<PathBuf>) -> Self {
        let home = home_dir
            .filter(|h| !h.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/Users/backplane"));

        let app_support = home.join("Library/Application Support/Backplane");
        let logs_dir = home.join("Library/Logs/Backplane");
        let caches_dir = home.join("Library/Caches/Backplane");

        let socket_path = socket_override
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| home.join(".local/share/containers/podman/machine/podman.sock"));

        let endpoint = RuntimeEndpoint::UnixSocket(socket_path);
        let runtime = Arc::new(PodmanRuntime::new(
            endpoint.clone(),
            RuntimeKind::PodmanMachine,
        ));

        let paths = PlatformPaths {
            config_dir: app_support.join("config"),
            data_dir: app_support.join("data"),
            state_dir: logs_dir,
            runtime_dir: caches_dir,
            runtime_endpoint: Some(endpoint),
        };

        Self {
            paths,
            arch: std::env::consts::ARCH.to_owned(),
            runtime,
            service_manager: Arc::new(StubServiceManager::new(
                "launchd",
                "launchd agent plist management is scheduled for Phase 3",
            )),
            ingress: Arc::new(StubIngressConnector::new(
                "cloudflared",
                "launchd cloudflared management is scheduled for Phase 3",
            )),
        }
    }
}

impl HostPlatform for MacosPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: OsFamily::Macos,
            arch: self.arch.clone(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanMachine],
            runtime_kind: Some(RuntimeKind::PodmanMachine),
            runtime_version: None,
            service_manager: "launchd".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec![
                "podman_machine_descriptor".to_owned(),
                "launchd_descriptor".to_owned(),
                "application_support_paths".to_owned(),
                "unix_socket_api".to_owned(),
            ],
            limitations: vec![
                "requires Podman machine Linux VM for Hermes containers".to_owned(),
                "Phase 1 uses configured or default Podman machine socket path without automatic machine inspection".to_owned(),
            ],
        }
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        MacosSystemProbe.host_facts()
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

/// Safe Phase 1 macOS [`SystemProbe`].
#[derive(Debug, Default, Clone, Copy)]
pub struct MacosSystemProbe;

impl SystemProbe for MacosSystemProbe {
    fn host_facts(&self) -> Result<HostFacts, PlatformError> {
        let hostname = std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "macos-host".to_owned());

        Ok(HostFacts {
            hostname,
            cpu_count: default_cpu_count(),
            memory_total_bytes: 0,
            disk_available_bytes: None,
            hardware: NodeHardware::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_paths_and_capabilities_follow_adr_0002() {
        let platform = MacosPlatform::from_home(Some("/Users/dev"), None);
        let caps = platform.capabilities();
        assert_eq!(caps.os, OsFamily::Macos);
        assert_eq!(caps.tier, SupportTier::Tier1);
        assert_eq!(caps.service_manager, "launchd");
        assert_eq!(caps.runtime_kind, Some(RuntimeKind::PodmanMachine));
        assert!(
            platform
                .paths()
                .config_dir
                .ends_with("Library/Application Support/Backplane/config")
        );
        assert!(
            platform
                .paths()
                .state_dir
                .ends_with("Library/Logs/Backplane")
        );
    }
}
