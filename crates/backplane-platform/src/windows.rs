//! Tier 2 Windows platform capability descriptor (ADR 0002).
//!
//! Phase 1 reports Windows Tier 2 metadata, conventional paths, and explicit limitations
//! without claiming runtime execution support.

use std::path::PathBuf;
use std::sync::Arc;

use backplane_domain::{NodeHardware, OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};

use crate::error::PlatformError;
use crate::types::{
    HostFacts, PlatformPaths, RuntimeEndpoint, StubIngressConnector, StubServiceManager,
    UnsupportedRuntime, default_cpu_count,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager};

const WINDOWS_LIMITATION_REASON: &str =
    "Windows Tier 2 Podman WSL2/named-pipe transport is not implemented in Phase 1";

/// Windows Tier 2 [`HostPlatform`] capability descriptor.
#[derive(Debug, Clone)]
pub struct WindowsPlatform {
    paths: PlatformPaths,
    arch: String,
    runtime: Arc<dyn ContainerRuntime>,
    service_manager: Arc<dyn ServiceManager>,
    ingress: Arc<dyn IngressConnector>,
}

impl WindowsPlatform {
    /// Detects Windows directory paths from standard environment variables.
    #[must_use]
    pub fn detect() -> Self {
        let program_data = std::env::var("ProgramData").ok();
        let local_app_data = std::env::var("LOCALAPPDATA").ok();
        Self::from_dirs(program_data.as_deref(), local_app_data.as_deref())
    }

    /// Constructs a [`WindowsPlatform`] from explicit directory roots for testing.
    #[must_use]
    pub fn from_dirs(program_data: Option<&str>, local_app_data: Option<&str>) -> Self {
        let system_root =
            PathBuf::from(program_data.unwrap_or(r"C:\ProgramData")).join("Backplane");
        let user_root = PathBuf::from(local_app_data.unwrap_or(r"C:\Users\Public\AppData\Local"))
            .join("Backplane");
        let endpoint = RuntimeEndpoint::NamedPipe(r"\\.\pipe\podman-machine-default".to_owned());

        let paths = PlatformPaths {
            config_dir: system_root.join("config"),
            data_dir: system_root.join("data"),
            state_dir: user_root.join("logs"),
            runtime_dir: user_root.join("run"),
            runtime_endpoint: Some(endpoint.clone()),
        };

        Self {
            paths,
            arch: std::env::consts::ARCH.to_owned(),
            runtime: Arc::new(UnsupportedRuntime::new(
                RuntimeKind::PodmanWsl2,
                Some(endpoint),
                WINDOWS_LIMITATION_REASON,
            )),
            service_manager: Arc::new(StubServiceManager::new(
                "windows-scm",
                "Windows SCM service installation is not implemented in Phase 1",
            )),
            ingress: Arc::new(StubIngressConnector::new(
                "cloudflared",
                "Windows cloudflared management is not implemented in Phase 1",
            )),
        }
    }
}

impl HostPlatform for WindowsPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: OsFamily::Windows,
            arch: self.arch.clone(),
            tier: SupportTier::Tier2,
            runtime_kinds: vec![RuntimeKind::PodmanWsl2, RuntimeKind::PodmanRemote],
            runtime_kind: Some(RuntimeKind::PodmanWsl2),
            runtime_version: None,
            service_manager: "windows-scm".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec!["capability_descriptor".to_owned()],
            limitations: vec![
                "Tier 2 platform: best-effort and not release-gating".to_owned(),
                "requires WSL2 Podman machine or remote Linux Podman endpoint".to_owned(),
                "native Windows containers are not supported".to_owned(),
                WINDOWS_LIMITATION_REASON.to_owned(),
            ],
        }
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        let hostname = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "windows-host".to_owned());

        Ok(HostFacts {
            hostname,
            cpu_count: default_cpu_count(),
            memory_total_bytes: 0,
            disk_available_bytes: None,
            hardware: NodeHardware::default(),
        })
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
    use super::*;

    #[tokio::test]
    async fn windows_adapter_reports_tier2_and_fails_closed_on_runtime() {
        let platform = WindowsPlatform::from_dirs(None, None);
        let caps = platform.capabilities();
        assert_eq!(caps.os, OsFamily::Windows);
        assert_eq!(caps.tier, SupportTier::Tier2);
        assert!(!caps.limitations.is_empty());

        let err = platform
            .runtime()
            .list_containers()
            .await
            .expect_err("Phase 1 Windows runtime must fail closed");
        assert!(matches!(err, PlatformError::UnsupportedOperation { .. }));
    }
}
