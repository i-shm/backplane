//! Container snapshot normalization, heartbeat construction, and exponential backoff calculation.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::time::Duration;

use backplane_domain::{
    AgentHeartbeat, DesktopStatus, HealthStatus, InstanceProfile, LABEL_COMPUTER_USE_READY,
    LABEL_DESKTOP_DETAIL, LABEL_DESKTOP_DISPLAY, LABEL_PROFILE, LABEL_URL, LABEL_VERSION,
    NodeFacts, NodeId, PlatformCapabilities, ReportedContainer, ReportedInstance,
};
use backplane_platform::{HostFacts, RuntimeContainer, RuntimeVersion};
use chrono::{DateTime, Utc};

/// Identity and timestamp metadata attached to a generated [`AgentHeartbeat`].
#[derive(Debug, Clone, Copy)]
pub struct HeartbeatContext<'a> {
    /// Stable UUID identifying this node.
    pub node_id: NodeId,
    /// Human-readable node name.
    pub node_name: &'a str,
    /// Running `backplane-agent` version string.
    pub agent_version: &'a str,
    /// UTC timestamp when the heartbeat was assembled.
    pub sent_at: DateTime<Utc>,
}

/// Converts a platform [`RuntimeContainer`] into a domain [`ReportedContainer`].
#[must_use]
pub fn map_runtime_container(container: &RuntimeContainer) -> ReportedContainer {
    let url = container
        .labels
        .get(LABEL_URL)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let version = container
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| extract_version_label(&container.labels));

    let image_digest = container
        .image_digest
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let image_created_at = container
        .image_created_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            container
                .labels
                .get("org.opencontainers.image.created")
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        });

    let profile = container
        .labels
        .get(LABEL_PROFILE)
        .and_then(|raw| InstanceProfile::from_str(raw).ok());

    let desktop_status = derive_desktop_status(container, profile);

    ReportedContainer {
        container_id: container.id.clone(),
        name: container.name.trim().trim_start_matches('/').to_owned(),
        image: container.image.clone(),
        state: container.state.clone(),
        status_text: container.status_text.clone(),
        health: container.health,
        ports: container.ports.clone(),
        url,
        version,
        image_digest,
        image_created_at,
        profile,
        desktop_status,
    }
}

fn extract_version_label(labels: &BTreeMap<String, String>) -> Option<String> {
    for key in [
        LABEL_VERSION,
        "hermes.version",
        "org.opencontainers.image.version",
    ] {
        if let Some(val) = labels.get(key).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            return Some(val.to_owned());
        }
    }
    None
}

fn derive_desktop_status(
    container: &RuntimeContainer,
    profile: Option<InstanceProfile>,
) -> Option<DesktopStatus> {
    if profile != Some(InstanceProfile::Desktop) {
        return None;
    }

    let is_running = container.state.eq_ignore_ascii_case("running");
    let is_unhealthy = container.health == Some(HealthStatus::Unhealthy);
    let ready_label = container
        .labels
        .get(LABEL_COMPUTER_USE_READY)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
    let computer_use_ready = is_running && !is_unhealthy && ready_label;

    let display = container
        .labels
        .get(LABEL_DESKTOP_DISPLAY)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    let detail = container
        .labels
        .get(LABEL_DESKTOP_DETAIL)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if computer_use_ready {
                Some("desktop runtime active".to_owned())
            } else if is_running {
                Some("desktop profile configured; computer-use readiness not reported".to_owned())
            } else {
                Some("desktop container is not running".to_owned())
            }
        });

    Some(DesktopStatus {
        available: true,
        computer_use_ready,
        display,
        detail,
    })
}

/// Builds a complete, deterministically sorted [`AgentHeartbeat`] from probed host/runtime state.
#[must_use]
pub fn build_heartbeat(
    ctx: HeartbeatContext<'_>,
    facts: &HostFacts,
    mut platform: PlatformCapabilities,
    runtime_version: Option<&RuntimeVersion>,
    containers: &[RuntimeContainer],
) -> AgentHeartbeat {
    let version_str = runtime_version.map(|v| v.version.clone());
    if version_str.is_some() {
        platform.runtime_version = version_str.clone();
    }

    let mut instances: Vec<ReportedInstance> = containers
        .iter()
        .map(map_runtime_container)
        .map(ReportedInstance::from)
        .collect();
    instances.sort_by(|a, b| a.name.cmp(&b.name));

    let node = NodeFacts {
        name: ctx.node_name.trim().to_owned(),
        cpu_count: facts.cpu_count,
        memory_total_bytes: facts.memory_total_bytes,
        disk_available_bytes: facts.disk_available_bytes,
        podman_version: version_str,
        agent_version: ctx.agent_version.to_owned(),
        labels: BTreeMap::new(),
        hardware: facts.hardware.clone(),
    };

    AgentHeartbeat {
        node_id: ctx.node_id,
        sent_at: ctx.sent_at,
        node,
        platform,
        instances,
        metrics: None,
    }
}

/// Computes exponential backoff duration `base_secs * 2^attempt`, capped at `max_secs`.
#[must_use]
pub fn next_backoff(attempt: u32, base_secs: u64, max_secs: u64) -> Duration {
    let effective_base = base_secs.max(1);
    let effective_max = max_secs.max(effective_base);
    let shift = attempt.min(62);
    let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
    let secs = effective_base.saturating_mul(factor).min(effective_max);
    Duration::from_secs(secs)
}

#[cfg(test)]
mod tests {
    use backplane_domain::{
        InstanceState, NodeDisk, NodeGpu, NodeHardware, OsFamily, RuntimeKind, SupportTier,
    };
    use uuid::Uuid;

    use super::*;

    #[test]
    fn builds_heartbeat_with_mapped_states_and_platform_version() {
        let node_id = Uuid::nil();
        let facts = HostFacts {
            hostname: "host-a".to_owned(),
            cpu_count: 16,
            memory_total_bytes: 32 * 1024 * 1024 * 1024,
            disk_available_bytes: Some(500 * 1024 * 1024 * 1024),
            hardware: NodeHardware::default(),
        };
        let caps = PlatformCapabilities {
            os: OsFamily::Linux,
            arch: "x86_64".to_owned(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: None,
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec!["rootless_podman".to_owned()],
            limitations: Vec::new(),
        };
        let runtime_ver = RuntimeVersion {
            version: "5.0.1".to_owned(),
            api_version: Some("4.0.0".to_owned()),
            os_arch: Some("linux/amd64".to_owned()),
        };

        let containers = vec![
            RuntimeContainer {
                id: "c2".to_owned(),
                name: "/hermes-z".to_owned(),
                image: "hermes:latest".to_owned(),
                state: "dead".to_owned(),
                status_text: Some("Dead".to_owned()),
                health: None,
                ports: Vec::new(),
                labels: BTreeMap::new(),
                restart_count: None,
                version: None,
                image_digest: None,
                image_created_at: None,
            },
            RuntimeContainer {
                id: "c1".to_owned(),
                name: "/hermes-a".to_owned(),
                image: "hermes:latest".to_owned(),
                state: "running".to_owned(),
                status_text: Some("Up 5m (healthy)".to_owned()),
                health: Some(HealthStatus::Healthy),
                ports: Vec::new(),
                labels: BTreeMap::from([
                    (
                        "backplane.url".to_owned(),
                        "https://a.example.com".to_owned(),
                    ),
                    (LABEL_PROFILE.to_owned(), "desktop".to_owned()),
                    (LABEL_DESKTOP_DISPLAY.to_owned(), ":99".to_owned()),
                ]),
                restart_count: None,
                version: Some("1.3.0".to_owned()),
                image_digest: Some("sha256:abcdef".to_owned()),
                image_created_at: Some("2026-12-28T00:00:00Z".to_owned()),
            },
        ];

        let ctx = HeartbeatContext {
            node_id,
            node_name: "node-prod-1",
            agent_version: "0.1.0",
            sent_at: Utc::now(),
        };

        let hb = build_heartbeat(ctx, &facts, caps, Some(&runtime_ver), &containers);

        assert_eq!(hb.node.name, "node-prod-1");
        assert_eq!(hb.node.podman_version.as_deref(), Some("5.0.1"));
        assert_eq!(hb.platform.runtime_version.as_deref(), Some("5.0.1"));
        assert_eq!(hb.instances.len(), 2);
        assert_eq!(hb.instances[0].name, "hermes-a");
        assert_eq!(hb.instances[0].state, InstanceState::Running);
        assert_eq!(
            hb.instances[0].url.as_deref(),
            Some("https://a.example.com")
        );
        assert_eq!(hb.instances[0].version.as_deref(), Some("1.3.0"));
        assert_eq!(
            hb.instances[0].image_digest.as_deref(),
            Some("sha256:abcdef")
        );
        assert_eq!(
            hb.instances[0].image_created_at.as_deref(),
            Some("2026-12-28T00:00:00Z")
        );
        assert_eq!(hb.instances[0].profile, Some(InstanceProfile::Desktop));
        let desktop = hb.instances[0]
            .desktop_status
            .as_ref()
            .expect("desktop status derived for desktop profile");
        assert!(desktop.available);
        assert!(
            !desktop.computer_use_ready,
            "computer_use_ready must stay false until explicitly reported"
        );
        assert_eq!(desktop.display.as_deref(), Some(":99"));
        assert_eq!(hb.instances[1].name, "hermes-z");
        assert_eq!(hb.instances[1].state, InstanceState::Failed);
        assert_eq!(hb.instances[1].health, HealthStatus::Unknown);
        assert_eq!(hb.instances[1].profile, None);
        assert_eq!(hb.instances[1].desktop_status, None);
    }

    #[test]
    fn build_heartbeat_propagates_host_hardware() {
        let hardware = NodeHardware {
            cpu_model: Some("Intel(R) Xeon(R) Gold 6338".to_owned()),
            physical_cores: Some(32),
            kernel_version: Some("6.8.0-49-generic".to_owned()),
            os_pretty_name: Some("Ubuntu 24.04.1 LTS".to_owned()),
            swap_total_bytes: Some(8 * 1024 * 1024 * 1024),
            disks: vec![NodeDisk {
                mount: "/".to_owned(),
                device: Some("/dev/nvme0n1p2".to_owned()),
                total_bytes: 1_000_000_000_000,
                available_bytes: 600_000_000_000,
            }],
            gpus: vec![NodeGpu {
                index: 0,
                name: "NVIDIA L40S".to_owned(),
                vendor: Some("NVIDIA".to_owned()),
                memory_total_bytes: Some(48 * 1024 * 1024 * 1024),
                driver_version: Some("550.90.07".to_owned()),
            }],
        };
        let facts = HostFacts {
            hostname: "gpu-host".to_owned(),
            cpu_count: 64,
            memory_total_bytes: 256 * 1024 * 1024 * 1024,
            disk_available_bytes: Some(600_000_000_000),
            hardware: hardware.clone(),
        };
        let caps = PlatformCapabilities {
            os: OsFamily::Linux,
            arch: "x86_64".to_owned(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: None,
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: Vec::new(),
            limitations: Vec::new(),
        };
        let ctx = HeartbeatContext {
            node_id: Uuid::nil(),
            node_name: "gpu-node-01",
            agent_version: "0.1.0",
            sent_at: Utc::now(),
        };

        let hb = build_heartbeat(ctx, &facts, caps, None, &[]);
        assert_eq!(hb.node.hardware, hardware);
        assert_eq!(hb.metrics, None);
    }

    #[test]
    fn exponential_backoff_doubles_and_caps_at_60s() {
        assert_eq!(next_backoff(0, 1, 60), Duration::from_secs(1));
        assert_eq!(next_backoff(1, 1, 60), Duration::from_secs(2));
        assert_eq!(next_backoff(2, 1, 60), Duration::from_secs(4));
        assert_eq!(next_backoff(5, 1, 60), Duration::from_secs(32));
        assert_eq!(next_backoff(6, 1, 60), Duration::from_secs(60));
        assert_eq!(next_backoff(100, 1, 60), Duration::from_secs(60));
    }
}
