//! Tier 2 FreeBSD platform capability descriptor (ADR 0002).
//!
//! Phase 1 reports FreeBSD Tier 2 metadata, conventional paths, and explicit limitations
//! without claiming native container runtime support.

use std::path::PathBuf;
use std::sync::Arc;

use backplane_domain::{NodeHardware, OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};

use crate::error::PlatformError;
use crate::types::{
    HostFacts, PlatformPaths, RuntimeEndpoint, StubIngressConnector, StubServiceManager,
    UnsupportedRuntime, default_cpu_count,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager};

const FREEBSD_LIMITATION_REASON: &str =
    "FreeBSD Tier 2 remote/VM Podman transport is not implemented in Phase 1";

/// FreeBSD Tier 2 [`HostPlatform`] capability descriptor.
#[derive(Debug, Clone)]
pub struct FreebsdPlatform {
    paths: PlatformPaths,
    arch: String,
    runtime: Arc<dyn ContainerRuntime>,
    service_manager: Arc<dyn ServiceManager>,
    ingress: Arc<dyn IngressConnector>,
}

impl FreebsdPlatform {
    /// Detects FreeBSD paths from the process environment.
    #[must_use]
    pub fn detect() -> Self {
        let home = std::env::var("HOME").ok();
        Self::from_home(home.as_deref())
    }

    /// Constructs a [`FreebsdPlatform`] from an explicit home directory for testing.
    #[must_use]
    pub fn from_home(home_dir: Option<&str>) -> Self {
        let home = home_dir
            .filter(|h| !h.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/db/backplane"));

        let endpoint = RuntimeEndpoint::Ssh {
            target: "podman@localhost".to_owned(),
        };

        let paths = PlatformPaths {
            config_dir: home.join(".config/backplane"),
            data_dir: PathBuf::from("/var/db/backplane"),
            state_dir: PathBuf::from("/var/log/backplane"),
            runtime_dir: PathBuf::from("/var/run/backplane"),
            runtime_endpoint: Some(endpoint.clone()),
        };

        Self {
            paths,
            arch: std::env::consts::ARCH.to_owned(),
            runtime: Arc::new(UnsupportedRuntime::new(
                RuntimeKind::PodmanRemote,
                Some(endpoint),
                FREEBSD_LIMITATION_REASON,
            )),
            service_manager: Arc::new(StubServiceManager::new(
                "rc.d",
                "FreeBSD rc.d service installation is not implemented in Phase 1",
            )),
            ingress: Arc::new(StubIngressConnector::new(
                "cloudflared",
                "FreeBSD cloudflared management is not implemented in Phase 1",
            )),
        }
    }
}

impl HostPlatform for FreebsdPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: OsFamily::Freebsd,
            arch: self.arch.clone(),
            tier: SupportTier::Tier2,
            runtime_kinds: vec![RuntimeKind::PodmanRemote, RuntimeKind::PodmanMachine],
            runtime_kind: Some(RuntimeKind::PodmanRemote),
            runtime_version: None,
            service_manager: "rc.d".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec!["capability_descriptor".to_owned()],
            limitations: vec![
                "Tier 2 platform: best-effort and not release-gating".to_owned(),
                "Podman is not assumed native; requires an external Linux VM or remote Podman endpoint".to_owned(),
                FREEBSD_LIMITATION_REASON.to_owned(),
            ],
        }
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        let hostname = std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "freebsd-host".to_owned());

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
    async fn freebsd_adapter_reports_tier2_and_fails_closed_on_runtime() {
        let platform = FreebsdPlatform::from_home(Some("/home/bsd"));
        let caps = platform.capabilities();
        assert_eq!(caps.os, OsFamily::Freebsd);
        assert_eq!(caps.tier, SupportTier::Tier2);
        assert!(!caps.limitations.is_empty());

        let err = platform
            .runtime()
            .version()
            .await
            .expect_err("Phase 1 FreeBSD runtime must fail closed");
        assert!(matches!(err, PlatformError::UnsupportedOperation { .. }));
    }
}
