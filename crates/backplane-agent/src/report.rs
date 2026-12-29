//! Container snapshot normalization, heartbeat construction, and exponential backoff calculation.

use std::collections::BTreeMap;
use std::time::Duration;

use backplane_domain::{
    AgentHeartbeat, NodeFacts, NodeId, PlatformCapabilities, ReportedContainer, ReportedInstance,
};
use backplane_platform::{HostFacts, RuntimeContainer, RuntimeVersion};
use chrono::{DateTime, Utc};

const BACKPLANE_URL_LABEL: &str = "backplane.url";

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
        .get(BACKPLANE_URL_LABEL)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());

    ReportedContainer {
        container_id: container.id.clone(),
        name: container.name.trim().trim_start_matches('/').to_owned(),
        image: container.image.clone(),
        state: container.state.clone(),
        status_text: container.status_text.clone(),
        health: container.health,
        ports: container.ports.clone(),
        url,
    }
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
    };

    AgentHeartbeat {
        node_id: ctx.node_id,
        sent_at: ctx.sent_at,
        node,
        platform,
        instances,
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
    use backplane_domain::{HealthStatus, InstanceState, OsFamily, RuntimeKind, SupportTier};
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
            },
            RuntimeContainer {
                id: "c1".to_owned(),
                name: "/hermes-a".to_owned(),
                image: "hermes:latest".to_owned(),
                state: "running".to_owned(),
                status_text: Some("Up 5m (healthy)".to_owned()),
                health: Some(HealthStatus::Healthy),
                ports: Vec::new(),
                labels: BTreeMap::from([(
                    "backplane.url".to_owned(),
                    "https://a.example.com".to_owned(),
                )]),
                restart_count: None,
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
        assert_eq!(hb.instances[1].name, "hermes-z");
        assert_eq!(hb.instances[1].state, InstanceState::Failed);
        assert_eq!(hb.instances[1].health, HealthStatus::Unknown);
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
