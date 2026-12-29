//! Tier 1 Linux platform adapter (rootless Podman, XDG paths, `/proc` host probe, systemd user metadata).

use std::path::PathBuf;
use std::sync::Arc;

use backplane_domain::{OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};

use crate::error::PlatformError;
use crate::podman::PodmanRuntime;
use crate::types::{
    HostFacts, PlatformPaths, RuntimeEndpoint, StubIngressConnector, StubServiceManager,
    default_cpu_count,
};
use crate::{ContainerRuntime, HostPlatform, IngressConnector, ServiceManager, SystemProbe};

/// Linux Tier 1 [`HostPlatform`] adapter.
#[derive(Debug, Clone)]
pub struct LinuxPlatform {
    paths: PlatformPaths,
    arch: String,
    runtime: Arc<PodmanRuntime>,
    service_manager: Arc<dyn ServiceManager>,
    ingress: Arc<dyn IngressConnector>,
}

impl LinuxPlatform {
    /// Detects Linux XDG paths and rootless Podman Unix socket from the process environment.
    #[must_use]
    pub fn detect(socket_override: Option<PathBuf>) -> Self {
        let env_socket = std::env::var_os("BACKPLANE_PODMAN_SOCKET").map(PathBuf::from);
        let xdg_runtime = std::env::var("XDG_RUNTIME_DIR").ok();
        let home = std::env::var("HOME").ok();
        let uid = read_linux_uid();
        let resolved_override = socket_override.or(env_socket);
        Self::from_resolved(
            resolved_override,
            xdg_runtime.as_deref(),
            home.as_deref(),
            uid,
        )
    }

    /// Constructs a [`LinuxPlatform`] from explicit environment inputs for deterministic tests.
    #[must_use]
    pub fn from_env_values(
        socket_override: Option<PathBuf>,
        xdg_runtime_dir: Option<&str>,
        home_dir: Option<&str>,
    ) -> Self {
        Self::from_resolved(socket_override, xdg_runtime_dir, home_dir, Some(1000))
    }

    fn from_resolved(
        socket_override: Option<PathBuf>,
        xdg_runtime_dir: Option<&str>,
        home_dir: Option<&str>,
        uid: Option<u32>,
    ) -> Self {
        let home = home_dir
            .filter(|h| !h.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/var/lib/backplane"));

        let config_dir = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("backplane");

        let data_dir = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("backplane");

        let state_dir = std::env::var("XDG_STATE_HOME")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/state"))
            .join("backplane");

        let runtime_dir = xdg_runtime_dir
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| uid.map(|id| PathBuf::from(format!("/run/user/{id}"))))
            .unwrap_or_else(|| PathBuf::from("/run"))
            .join("backplane");

        let socket_path = resolve_podman_socket(socket_override, xdg_runtime_dir, uid);
        let endpoint = RuntimeEndpoint::UnixSocket(socket_path);
        let runtime = Arc::new(PodmanRuntime::new(
            endpoint.clone(),
            RuntimeKind::PodmanRootless,
        ));

        let paths = PlatformPaths {
            config_dir,
            data_dir,
            state_dir,
            runtime_dir,
            runtime_endpoint: Some(endpoint),
        };

        Self {
            paths,
            arch: std::env::consts::ARCH.to_owned(),
            runtime,
            service_manager: Arc::new(StubServiceManager::new(
                "systemd-user",
                "systemd D-Bus service mutations are scheduled for Phase 2",
            )),
            ingress: Arc::new(StubIngressConnector::new(
                "cloudflared",
                "cloudflared route configuration is scheduled for Phase 2",
            )),
        }
    }
}

impl HostPlatform for LinuxPlatform {
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            os: OsFamily::Linux,
            arch: self.arch.clone(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: None,
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec![
                "rootless_podman".to_owned(),
                "unix_socket_api".to_owned(),
                "systemd_user".to_owned(),
                "quadlet".to_owned(),
                "container_discovery".to_owned(),
                "container_lifecycle".to_owned(),
            ],
            limitations: Vec::new(),
        }
    }

    fn paths(&self) -> &PlatformPaths {
        &self.paths
    }

    fn probe(&self) -> Result<HostFacts, PlatformError> {
        LinuxSystemProbe.host_facts()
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

/// Linux `/proc`-backed [`SystemProbe`] implementation with safe fallbacks.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxSystemProbe;

impl SystemProbe for LinuxSystemProbe {
    fn host_facts(&self) -> Result<HostFacts, PlatformError> {
        let hostname = std::fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "linux-host".to_owned());

        let memory_total_bytes = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|content| parse_meminfo_total_bytes(&content))
            .unwrap_or(0);

        Ok(HostFacts {
            hostname,
            cpu_count: default_cpu_count(),
            memory_total_bytes,
            disk_available_bytes: None,
        })
    }
}

/// Resolves the rootless Podman socket path using explicit override, `XDG_RUNTIME_DIR`, or UID fallback.
#[must_use]
pub fn resolve_podman_socket(
    socket_override: Option<PathBuf>,
    xdg_runtime_dir: Option<&str>,
    uid: Option<u32>,
) -> PathBuf {
    if let Some(path) = socket_override.filter(|p| !p.as_os_str().is_empty()) {
        return path;
    }
    if let Some(xdg) = xdg_runtime_dir.filter(|v| !v.trim().is_empty()) {
        return PathBuf::from(xdg).join("podman/podman.sock");
    }
    if let Some(uid_value) = uid {
        return PathBuf::from(format!("/run/user/{uid_value}/podman/podman.sock"));
    }
    PathBuf::from("/run/podman/podman.sock")
}

/// Parses `MemTotal` in bytes from Linux `/proc/meminfo` text.
#[must_use]
pub fn parse_meminfo_total_bytes(meminfo: &str) -> Option<u64> {
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb_str = rest.split_whitespace().next()?;
            let kb: u64 = kb_str.parse().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

/// Parses the real UID from Linux `/proc/self/status` text without `unsafe` or `libc`.
#[must_use]
pub fn parse_proc_status_uid(status_text: &str) -> Option<u32> {
    for line in status_text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let uid_str = rest.split_whitespace().next()?;
            return uid_str.parse().ok();
        }
    }
    None
}

fn read_linux_uid() -> Option<u32> {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|content| parse_proc_status_uid(&content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_total_bytes() {
        let sample = "MemTotal:       16384000 kB\nMemFree:         4000000 kB\n";
        assert_eq!(parse_meminfo_total_bytes(sample), Some(16_384_000 * 1024));
        assert_eq!(parse_meminfo_total_bytes("MemFree: 123 kB\n"), None);
    }

    #[test]
    fn parses_proc_status_uid() {
        let sample = "Name:\tbackplane-agent\nUid:\t1001\t1001\t1001\t1001\n";
        assert_eq!(parse_proc_status_uid(sample), Some(1001));
        assert_eq!(parse_proc_status_uid("Name:\tfoo\n"), None);
    }

    #[test]
    fn resolves_podman_socket_precedence() {
        let custom = PathBuf::from("/custom/podman.sock");
        assert_eq!(
            resolve_podman_socket(Some(custom.clone()), Some("/run/user/1000"), Some(1000)),
            custom
        );
        assert_eq!(
            resolve_podman_socket(None, Some("/run/user/2000"), Some(1000)),
            PathBuf::from("/run/user/2000/podman/podman.sock")
        );
        assert_eq!(
            resolve_podman_socket(None, None, Some(1005)),
            PathBuf::from("/run/user/1005/podman/podman.sock")
        );
        assert_eq!(
            resolve_podman_socket(None, None, None),
            PathBuf::from("/run/podman/podman.sock")
        );
    }

    #[test]
    fn linux_platform_reports_tier1_and_endpoint() {
        let platform =
            LinuxPlatform::from_env_values(None, Some("/run/user/1000"), Some("/home/alice"));
        let caps = platform.capabilities();
        assert_eq!(caps.os, OsFamily::Linux);
        assert_eq!(caps.tier, SupportTier::Tier1);
        assert_eq!(caps.runtime_kind, Some(RuntimeKind::PodmanRootless));
        assert_eq!(caps.service_manager, "systemd-user");
        assert_eq!(
            platform.paths().runtime_endpoint,
            Some(RuntimeEndpoint::UnixSocket(PathBuf::from(
                "/run/user/1000/podman/podman.sock"
            )))
        );
    }
}
