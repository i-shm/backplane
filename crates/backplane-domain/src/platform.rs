//! OS-independent platform capability descriptor types shared across agent and control plane.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Host operating system family reported by a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OsFamily {
    /// Linux host (Tier 1).
    Linux,
    /// macOS host (Tier 1).
    Macos,
    /// Windows host (Tier 2).
    Windows,
    /// FreeBSD host (Tier 2).
    Freebsd,
    /// Unrecognized operating system.
    Unknown,
}

/// Platform support tier defined by ADR 0002.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SupportTier {
    /// Full release-gated support.
    Tier1,
    /// Best-effort documented subset; not release-gating.
    Tier2,
    /// Platform without an active adapter.
    Unsupported,
}

/// Container runtime kind used by a node agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    /// Native Linux rootless Podman via Unix socket.
    PodmanRootless,
    /// Podman running inside a managed Linux VM (e.g. macOS Podman machine).
    PodmanMachine,
    /// Podman running inside Windows WSL2.
    PodmanWsl2,
    /// Remote Podman REST endpoint over SSH or TCP+TLS.
    PodmanRemote,
}

/// Platform capability block reported on every node heartbeat and exposed in fleet inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PlatformCapabilities {
    /// Host operating system family.
    pub os: OsFamily,
    /// Host CPU architecture (for example `x86_64` or `aarch64`).
    pub arch: String,
    /// Support tier for this host platform.
    pub tier: SupportTier,
    /// All container runtime kinds supported by this platform adapter.
    #[serde(default)]
    pub runtime_kinds: Vec<RuntimeKind>,
    /// Active container runtime kind configured on this node, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_kind: Option<RuntimeKind>,
    /// Reported container runtime version string, if discovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_version: Option<String>,
    /// Host service manager identifier (for example `systemd-user`, `launchd`, `windows-scm`, `rc.d`).
    pub service_manager: String,
    /// Ingress connector kind (for example `cloudflared`).
    pub ingress_kind: String,
    /// Whether the Hermes Bot Screen works in containers on this host (always true when Linux containers run).
    #[serde(default = "default_supports_bot_screen")]
    pub supports_bot_screen: bool,
    /// Named capabilities enabled on this node.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Explicit limitations and prerequisites reported by this platform adapter.
    #[serde(default)]
    pub limitations: Vec<String>,
}

const fn default_supports_bot_screen() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_capabilities_json_roundtrip() {
        let caps = PlatformCapabilities {
            os: OsFamily::Linux,
            arch: "x86_64".to_owned(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: Some("4.9.3".to_owned()),
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec!["rootless_podman".to_owned(), "unix_socket_api".to_owned()],
            limitations: Vec::new(),
        };

        let json = serde_json::to_string(&caps).expect("serialize PlatformCapabilities");
        assert!(json.contains("\"tier\":\"tier1\""));
        assert!(json.contains("\"runtime_kind\":\"podman_rootless\""));
        let decoded: PlatformCapabilities =
            serde_json::from_str(&json).expect("deserialize PlatformCapabilities");
        assert_eq!(decoded, caps);
    }
}
