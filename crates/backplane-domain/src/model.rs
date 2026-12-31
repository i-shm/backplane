//! Core fleet, node, instance, and heartbeat models.

use std::collections::BTreeMap;
use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::lifecycle::{InstanceManagedFields, InstanceProfile};
use crate::platform::PlatformCapabilities;
use crate::state::{HealthStatus, InstanceState, NodeStatus, map_podman_state};

/// Unique identifier for a Backplane node.
pub type NodeId = Uuid;

/// Alias for the platform capability payload reported by a node agent.
pub type ReportedPlatform = PlatformCapabilities;

/// Deterministic opaque identifier for a Hermes instance.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
pub struct InstanceId(pub String);

impl InstanceId {
    /// Creates an [`InstanceId`] from an opaque string.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Derives a stable, deterministic [`InstanceId`] from a node ID and container name.
    #[must_use]
    pub fn deterministic(node_id: NodeId, container_name: &str) -> Self {
        let normalized = container_name.trim().trim_start_matches('/');
        Self(format!("{node_id}:{normalized}"))
    }

    /// Returns the identifier string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for InstanceId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for InstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for InstanceId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for InstanceId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Container port exposure mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PortMapping {
    /// Container-side port number.
    pub container_port: u16,
    /// Optional host-side published port number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_port: Option<u16>,
    /// Optional host bind IP address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ip: Option<String>,
    /// Transport protocol (`tcp` or `udp`).
    pub protocol: String,
}

/// Host capacity and agent metadata reported in a heartbeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodeFacts {
    /// Human-readable unique node name.
    pub name: String,
    /// Logical CPU count reported by the host.
    pub cpu_count: u32,
    /// Total host memory in bytes.
    pub memory_total_bytes: u64,
    /// Optional available disk space in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_available_bytes: Option<u64>,
    /// Reported Podman version string, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub podman_version: Option<String>,
    /// Running node agent version string.
    pub agent_version: String,
    /// Deterministic key-value labels attached to the node.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// Observed desktop and computer-use runtime availability for an instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DesktopStatus {
    /// Whether a desktop runtime environment is available for this instance.
    #[serde(default)]
    pub available: bool,
    /// Whether computer-use automation is verified ready (`false` until confirmed).
    #[serde(default)]
    pub computer_use_ready: bool,
    /// Optional display identifier (for example `:99` or `wayland-0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// Optional human-readable diagnostic detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Raw container record discovered by a node agent before state normalization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReportedContainer {
    /// Container runtime identifier.
    pub container_id: String,
    /// Container name (leading slash stripped).
    pub name: String,
    /// Container image reference.
    pub image: String,
    /// Raw container runtime state string (for example `running`, `exited`).
    pub state: String,
    /// Optional human-readable status text (for example `Up 2 hours`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    /// Optional health status parsed from the container runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<HealthStatus>,
    /// Published container ports.
    #[serde(default)]
    pub ports: Vec<PortMapping>,
    /// Optional external HTTPS URL associated with this container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Optional Hermes/image semantic version parsed from container metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Optional OCI image digest (for example `sha256:...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_digest: Option<String>,
    /// Optional OCI image creation timestamp string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_created_at: Option<String>,
    /// Optional operational runtime profile derived from container labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<InstanceProfile>,
    /// Optional desktop/computer-use runtime status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_status: Option<DesktopStatus>,
}

/// Normalized instance state included in an [`AgentHeartbeat`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReportedInstance {
    /// Unique container/instance name on the node.
    pub name: String,
    /// Container image reference.
    pub image: String,
    /// Derived Backplane instance state.
    pub state: InstanceState,
    /// Optional human-readable runtime status text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    /// Container health status.
    pub health: HealthStatus,
    /// Published container ports.
    #[serde(default)]
    pub ports: Vec<PortMapping>,
    /// Optional external HTTPS URL for connecting to this Hermes instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Optional Hermes/image semantic version parsed from container metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Optional OCI image digest (for example `sha256:...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_digest: Option<String>,
    /// Optional OCI image creation timestamp string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_created_at: Option<String>,
    /// Optional operational runtime profile derived from container labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<InstanceProfile>,
    /// Optional desktop/computer-use runtime status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_status: Option<DesktopStatus>,
}

impl From<ReportedContainer> for ReportedInstance {
    fn from(container: ReportedContainer) -> Self {
        let state = map_podman_state(&container.state, container.health);
        let health = container.health.unwrap_or(HealthStatus::Unknown);
        let name = container.name.trim().trim_start_matches('/').to_owned();
        Self {
            name,
            image: container.image,
            state,
            status_text: container.status_text,
            health,
            ports: container.ports,
            url: container.url,
            version: container.version,
            image_digest: container.image_digest,
            image_created_at: container.image_created_at,
            profile: container.profile,
            desktop_status: container.desktop_status,
        }
    }
}

/// Heartbeat payload sent periodically by `backplane-agent` to `backplane-control`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgentHeartbeat {
    /// Stable node UUID.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// UTC timestamp when the heartbeat was generated by the agent.
    pub sent_at: DateTime<Utc>,
    /// Host capacity and agent metadata.
    pub node: NodeFacts,
    /// Reported OS, tier, runtime, and platform limitations.
    pub platform: PlatformCapabilities,
    /// Discovered Hermes instances running on this node.
    #[serde(default)]
    pub instances: Vec<ReportedInstance>,
}

/// Node inventory item exposed by `GET /api/v1/fleet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodeSummary {
    /// Stable node UUID.
    #[schema(value_type = String, format = Uuid)]
    pub id: NodeId,
    /// Unique human-readable node name.
    pub name: String,
    /// Current node liveness status.
    pub status: NodeStatus,
    /// Timestamp of the last accepted heartbeat.
    pub last_seen_at: DateTime<Utc>,
    /// Logical CPU count.
    pub cpu_count: u32,
    /// Total memory in bytes.
    pub memory_total_bytes: u64,
    /// Optional available disk space in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_available_bytes: Option<u64>,
    /// Reported Podman version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub podman_version: Option<String>,
    /// Reported node agent version.
    pub agent_version: String,
    /// Reported platform capability block, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<PlatformCapabilities>,
}

/// Instance inventory item exposed by `GET /api/v1/fleet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InstanceSummary {
    /// Deterministic instance identifier.
    pub id: InstanceId,
    /// Identifier of the hosting node.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Container/instance name on the hosting node.
    pub name: String,
    /// Container image reference.
    pub image: String,
    /// Current lifecycle state.
    pub state: InstanceState,
    /// Optional human-readable status text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    /// Current health status (`unknown` if the hosting node is offline).
    pub health: HealthStatus,
    /// Optional external HTTPS URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Published container ports.
    #[serde(default)]
    pub ports: Vec<PortMapping>,
    /// Whether Backplane owns and may mutate this instance.
    #[serde(default)]
    pub managed: bool,
    /// Operational runtime profile (`headless` or `desktop`; defaults to `headless`).
    #[serde(default)]
    pub profile: InstanceProfile,
    /// Optional Hermes/image semantic version reported by the node agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// True when reported version differs from the desired spec image version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_drift: Option<bool>,
    /// Optional OCI image digest reported by the node agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_digest: Option<String>,
    /// Optional OCI image creation timestamp reported by the node agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_created_at: Option<String>,
    /// Optional desktop/computer-use availability metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_status: Option<DesktopStatus>,
    /// Target lifecycle state requested by the control plane, if managed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desired_state: Option<String>,
    /// Monotonic declarative spec revision number (`0` for unmanaged containers).
    #[serde(default)]
    pub revision: u32,
    /// Most recent lifecycle job identifier affecting this instance, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_job_id: Option<String>,
    /// Last updated UTC timestamp.
    pub updated_at: DateTime<Utc>,
}

impl InstanceSummary {
    /// Extracts the managed lifecycle metadata fields for this instance.
    #[must_use]
    pub fn managed_fields(&self) -> InstanceManagedFields {
        InstanceManagedFields {
            managed: self.managed,
            desired_state: self.desired_state.clone(),
            revision: self.revision,
            last_job_id: self.last_job_id.clone(),
        }
    }
}

/// Aggregated counts for a [`FleetSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct FleetSummary {
    /// Total registered nodes.
    pub total_nodes: usize,
    /// Nodes currently online.
    pub online_nodes: usize,
    /// Nodes currently offline.
    pub offline_nodes: usize,
    /// Total discovered instances across all nodes.
    pub total_instances: usize,
    /// Instances in [`InstanceState::Running`].
    pub running_instances: usize,
    /// Instances in [`InstanceState::Degraded`] or [`InstanceState::Failed`].
    pub degraded_instances: usize,
}

/// Read-only fleet snapshot returned by `GET /api/v1/fleet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct FleetSnapshot {
    /// UTC timestamp when the snapshot was assembled.
    pub generated_at: DateTime<Utc>,
    /// Aggregate node and instance counters.
    pub summary: FleetSummary,
    /// Sorted list of known nodes.
    pub nodes: Vec<NodeSummary>,
    /// Sorted list of known instances.
    pub instances: Vec<InstanceSummary>,
}

/// Minimal acknowledgement response body used by `/healthz` and heartbeat ingestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OkResponse {
    /// Indicates request succeeded.
    pub ok: bool,
}

impl OkResponse {
    /// Constructs `{ "ok": true }`.
    #[must_use]
    pub const fn ok() -> Self {
        Self { ok: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{OsFamily, RuntimeKind, SupportTier};

    #[test]
    fn deterministic_instance_id_strips_leading_slash() {
        let node_id = Uuid::nil();
        let a = InstanceId::deterministic(node_id, "/hermes-alice");
        let b = InstanceId::deterministic(node_id, "hermes-alice");
        assert_eq!(a, b);
        assert_eq!(
            a.as_str(),
            "00000000-0000-0000-0000-000000000000:hermes-alice"
        );
    }

    #[test]
    fn reported_container_converts_into_reported_instance() {
        let container = ReportedContainer {
            container_id: "c123".to_owned(),
            name: "/hermes-bob".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: "running".to_owned(),
            status_text: Some("Up 3 hours (unhealthy)".to_owned()),
            health: Some(HealthStatus::Unhealthy),
            ports: vec![PortMapping {
                container_port: 9120,
                host_port: Some(19120),
                host_ip: Some("127.0.0.1".to_owned()),
                protocol: "tcp".to_owned(),
            }],
            url: Some("https://bob.example.com".to_owned()),
            version: Some("0.9.1".to_owned()),
            image_digest: Some("sha256:abcdef".to_owned()),
            image_created_at: Some("2026-12-20T00:00:00Z".to_owned()),
            profile: Some(InstanceProfile::Desktop),
            desktop_status: Some(DesktopStatus {
                available: true,
                computer_use_ready: false,
                display: Some(":99".to_owned()),
                detail: Some("desktop profile configured".to_owned()),
            }),
        };

        let instance = ReportedInstance::from(container);
        assert_eq!(instance.name, "hermes-bob");
        assert_eq!(instance.state, InstanceState::Degraded);
        assert_eq!(instance.health, HealthStatus::Unhealthy);
        assert_eq!(instance.ports.len(), 1);
        assert_eq!(instance.version.as_deref(), Some("0.9.1"));
        assert_eq!(instance.image_digest.as_deref(), Some("sha256:abcdef"));
        assert_eq!(instance.profile, Some(InstanceProfile::Desktop));
        assert!(
            instance
                .desktop_status
                .as_ref()
                .is_some_and(|d| d.available && !d.computer_use_ready)
        );
    }

    #[test]
    fn heartbeat_and_fleet_snapshot_json_roundtrip() {
        let now = Utc::now();
        let node_id = Uuid::new_v4();
        let platform = PlatformCapabilities {
            os: OsFamily::Linux,
            arch: "x86_64".to_owned(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: Some("4.9.3".to_owned()),
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec!["rootless_podman".to_owned()],
            limitations: Vec::new(),
        };

        let heartbeat = AgentHeartbeat {
            node_id,
            sent_at: now,
            node: NodeFacts {
                name: "node-01".to_owned(),
                cpu_count: 8,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                disk_available_bytes: Some(200 * 1024 * 1024 * 1024),
                podman_version: Some("4.9.3".to_owned()),
                agent_version: "0.1.0".to_owned(),
                labels: BTreeMap::from([("region".to_owned(), "cn-east".to_owned())]),
            },
            platform: platform.clone(),
            instances: vec![ReportedInstance {
                name: "hermes-alice".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
                state: InstanceState::Running,
                status_text: Some("Up 10m".to_owned()),
                health: HealthStatus::Healthy,
                ports: Vec::new(),
                url: None,
                version: Some("1.2.0".to_owned()),
                image_digest: Some("sha256:112233".to_owned()),
                image_created_at: Some("2026-12-28T00:00:00Z".to_owned()),
                profile: Some(InstanceProfile::Headless),
                desktop_status: None,
            }],
        };

        let hb_json = serde_json::to_string(&heartbeat).expect("serialize AgentHeartbeat");
        let hb_back: AgentHeartbeat =
            serde_json::from_str(&hb_json).expect("deserialize AgentHeartbeat");
        assert_eq!(hb_back, heartbeat);

        let snapshot = FleetSnapshot {
            generated_at: now,
            summary: FleetSummary {
                total_nodes: 1,
                online_nodes: 1,
                offline_nodes: 0,
                total_instances: 1,
                running_instances: 1,
                degraded_instances: 0,
            },
            nodes: vec![NodeSummary {
                id: node_id,
                name: "node-01".to_owned(),
                status: NodeStatus::Online,
                last_seen_at: now,
                cpu_count: 8,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                disk_available_bytes: Some(200 * 1024 * 1024 * 1024),
                podman_version: Some("4.9.3".to_owned()),
                agent_version: "0.1.0".to_owned(),
                platform: Some(platform),
            }],
            instances: vec![InstanceSummary {
                id: InstanceId::deterministic(node_id, "hermes-alice"),
                node_id,
                name: "hermes-alice".to_owned(),
                image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
                state: InstanceState::Running,
                status_text: Some("Up 10m".to_owned()),
                health: HealthStatus::Healthy,
                url: None,
                ports: Vec::new(),
                managed: false,
                profile: InstanceProfile::Headless,
                version: Some("1.2.0".to_owned()),
                version_drift: None,
                image_digest: Some("sha256:112233".to_owned()),
                image_created_at: Some("2026-12-28T00:00:00Z".to_owned()),
                desktop_status: None,
                desired_state: None,
                revision: 0,
                last_job_id: None,
                updated_at: now,
            }],
        };

        let snap_json = serde_json::to_string(&snapshot).expect("serialize FleetSnapshot");
        let snap_back: FleetSnapshot =
            serde_json::from_str(&snap_json).expect("deserialize FleetSnapshot");
        assert_eq!(snap_back, snapshot);
    }

    #[test]
    fn reported_instance_and_summary_deserialize_legacy_json_without_metadata_fields() {
        let legacy_reported: ReportedInstance = serde_json::from_str(
            r#"{"name":"hermes-legacy","image":"hermes:1","state":"running","health":"healthy"}"#,
        )
        .expect("deserialize legacy ReportedInstance");
        assert_eq!(legacy_reported.version, None);
        assert_eq!(legacy_reported.image_digest, None);
        assert_eq!(legacy_reported.image_created_at, None);
        assert_eq!(legacy_reported.profile, None);
        assert_eq!(legacy_reported.desktop_status, None);

        let now = Utc::now();
        let node_id = Uuid::nil();
        let legacy_summary_json = serde_json::json!({
            "id": format!("{node_id}:hermes-legacy"),
            "node_id": node_id,
            "name": "hermes-legacy",
            "image": "hermes:1",
            "state": "running",
            "health": "healthy",
            "updated_at": now,
        });
        let legacy_summary: InstanceSummary = serde_json::from_value(legacy_summary_json)
            .expect("deserialize legacy InstanceSummary");
        assert_eq!(legacy_summary.profile, InstanceProfile::Headless);
        assert_eq!(legacy_summary.version, None);
        assert_eq!(legacy_summary.image_digest, None);
        assert_eq!(legacy_summary.desktop_status, None);
    }

    #[test]
    fn node_id_fields_export_uuid_string_openapi_schemas() {
        use utoipa::PartialSchema;

        let mut schemas = Vec::new();
        AgentHeartbeat::schemas(&mut schemas);
        NodeSummary::schemas(&mut schemas);
        InstanceSummary::schemas(&mut schemas);

        for (type_name, schema, field_name) in [
            ("AgentHeartbeat", AgentHeartbeat::schema(), "node_id"),
            ("NodeSummary", NodeSummary::schema(), "id"),
            ("InstanceSummary", InstanceSummary::schema(), "node_id"),
        ] {
            let value = serde_json::to_value(schema).expect("serialize OpenAPI schema");
            let field = &value["properties"][field_name];
            assert_eq!(
                field["type"], "string",
                "{type_name}.{field_name} should serialize as OpenAPI string: {value}"
            );
            assert_eq!(
                field["format"], "uuid",
                "{type_name}.{field_name} should carry uuid format: {value}"
            );
        }
    }
}
