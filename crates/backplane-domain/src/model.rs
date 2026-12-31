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

/// Mounted host filesystem capacity reported in [`NodeHardware`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
pub struct NodeDisk {
    /// Filesystem mount point (for example `/` or `/data`).
    pub mount: String,
    /// Optional underlying block device or filesystem source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Total filesystem capacity in bytes.
    pub total_bytes: u64,
    /// Available filesystem capacity in bytes.
    pub available_bytes: u64,
}

/// Static GPU hardware descriptor reported in [`NodeHardware`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NodeGpu {
    /// Zero-based GPU index within the host's discovered GPU list.
    pub index: u32,
    /// Human-readable GPU product name.
    pub name: String,
    /// Optional hardware vendor label (for example `NVIDIA`, `AMD`, `Intel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    /// Optional total GPU VRAM in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
    /// Optional GPU driver version string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
}

/// Static host hardware, OS, disk, and GPU inventory reported by a node agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
pub struct NodeHardware {
    /// Optional CPU model name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_model: Option<String>,
    /// Optional count of physical CPU cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_cores: Option<u32>,
    /// Optional OS kernel release version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel_version: Option<String>,
    /// Optional human-readable OS distribution name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_pretty_name: Option<String>,
    /// Optional total swap capacity in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_total_bytes: Option<u64>,
    /// Mounted real filesystems discovered on the host.
    #[serde(default)]
    pub disks: Vec<NodeDisk>,
    /// Display or compute GPUs discovered on the host.
    #[serde(default)]
    pub gpus: Vec<NodeGpu>,
}

/// Per-GPU utilization, memory, and temperature point in a [`NodeMetricSample`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct NodeGpuMetric {
    /// Zero-based GPU index matching [`NodeGpu::index`].
    pub index: u32,
    /// Optional GPU compute utilization percentage (`0..=100`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utilization_percent: Option<f64>,
    /// Optional used GPU VRAM in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_bytes: Option<u64>,
    /// Optional total GPU VRAM in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
    /// Optional GPU core temperature in degrees Celsius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_c: Option<f64>,
}

/// Point-in-time host utilization sample emitted periodically by a node agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct NodeMetricSample {
    /// UTC timestamp when the metric sample was captured (or bucket start when downsampled).
    pub sampled_at: DateTime<Utc>,
    /// Host CPU utilization percentage over the sampling interval (`0..=100`).
    pub cpu_percent: f64,
    /// One-minute load average reported by the host.
    pub load1: f64,
    /// Used physical memory in bytes.
    pub memory_used_bytes: u64,
    /// Total physical memory in bytes.
    pub memory_total_bytes: u64,
    /// Used swap space in bytes.
    pub swap_used_bytes: u64,
    /// Total swap space in bytes.
    pub swap_total_bytes: u64,
    /// Summed used bytes across discovered real host filesystems.
    pub disk_used_bytes: u64,
    /// Summed total bytes across discovered real host filesystems.
    pub disk_total_bytes: u64,
    /// Optional per-GPU utilization samples.
    #[serde(default)]
    pub gpus: Vec<NodeGpuMetric>,
}

/// Time-series host metrics response returned by `GET /api/v1/nodes/{id}/metrics`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct NodeMetricsResponse {
    /// Identifier of the queried node.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Canonical time range string (for example `1h`, `6h`, `24h`, `7d`).
    pub range: String,
    /// Downsampling bucket width in seconds.
    pub bucket_seconds: u32,
    /// Chronologically sorted metric samples within the requested range.
    pub samples: Vec<NodeMetricSample>,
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
    /// Static host hardware, OS, disk, and GPU inventory.
    #[serde(default)]
    pub hardware: NodeHardware,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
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
    /// Optional per-minute host utilization sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<NodeMetricSample>,
}

/// Node inventory item exposed by `GET /api/v1/fleet`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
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
    /// Static host hardware, OS, disk, and GPU inventory.
    #[serde(default)]
    pub hardware: NodeHardware,
    /// Most recent host utilization sample recorded for this node, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_metrics: Option<NodeMetricSample>,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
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

        let hardware = NodeHardware {
            cpu_model: Some("AMD EPYC 7763".to_owned()),
            physical_cores: Some(4),
            kernel_version: Some("6.8.0-45-generic".to_owned()),
            os_pretty_name: Some("Ubuntu 24.04.1 LTS".to_owned()),
            swap_total_bytes: Some(4 * 1024 * 1024 * 1024),
            disks: vec![NodeDisk {
                mount: "/".to_owned(),
                device: Some("/dev/nvme0n1p2".to_owned()),
                total_bytes: 500 * 1024 * 1024 * 1024,
                available_bytes: 200 * 1024 * 1024 * 1024,
            }],
            gpus: vec![NodeGpu {
                index: 0,
                name: "NVIDIA GeForce RTX 4090".to_owned(),
                vendor: Some("NVIDIA".to_owned()),
                memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
                driver_version: Some("550.54.14".to_owned()),
            }],
        };

        let sample = NodeMetricSample {
            sampled_at: now,
            cpu_percent: 37.5,
            load1: 1.25,
            memory_used_bytes: 6 * 1024 * 1024 * 1024,
            memory_total_bytes: 16 * 1024 * 1024 * 1024,
            swap_used_bytes: 512 * 1024 * 1024,
            swap_total_bytes: 4 * 1024 * 1024 * 1024,
            disk_used_bytes: 300 * 1024 * 1024 * 1024,
            disk_total_bytes: 500 * 1024 * 1024 * 1024,
            gpus: vec![NodeGpuMetric {
                index: 0,
                utilization_percent: Some(45.0),
                memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
                memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
                temperature_c: Some(61.0),
            }],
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
                hardware: hardware.clone(),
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
            metrics: Some(sample.clone()),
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
                hardware,
                latest_metrics: Some(sample.clone()),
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

        let metrics_resp = NodeMetricsResponse {
            node_id,
            range: "24h".to_owned(),
            bucket_seconds: 300,
            samples: vec![sample],
        };
        let resp_json = serde_json::to_string(&metrics_resp).expect("serialize metrics response");
        let resp_back: NodeMetricsResponse =
            serde_json::from_str(&resp_json).expect("deserialize metrics response");
        assert_eq!(resp_back, metrics_resp);
    }

    #[test]
    fn legacy_heartbeat_and_node_summary_deserialize_without_hardware_or_metrics() {
        let now = Utc::now();
        let node_id = Uuid::nil();

        let legacy_hb_json = serde_json::json!({
            "node_id": node_id,
            "sent_at": now,
            "node": {
                "name": "legacy-node",
                "cpu_count": 4,
                "memory_total_bytes": 8589934592u64,
                "agent_version": "0.1.0"
            },
            "platform": {
                "os": "linux",
                "arch": "x86_64",
                "tier": "tier1",
                "service_manager": "systemd-user",
                "ingress_kind": "cloudflared"
            }
        });
        let legacy_hb: AgentHeartbeat =
            serde_json::from_value(legacy_hb_json).expect("deserialize legacy AgentHeartbeat");
        assert_eq!(legacy_hb.node.hardware, NodeHardware::default());
        assert_eq!(legacy_hb.metrics, None);

        let legacy_node_json = serde_json::json!({
            "id": node_id,
            "name": "legacy-node",
            "status": "online",
            "last_seen_at": now,
            "cpu_count": 4,
            "memory_total_bytes": 8589934592u64,
            "agent_version": "0.1.0"
        });
        let legacy_node: NodeSummary =
            serde_json::from_value(legacy_node_json).expect("deserialize legacy NodeSummary");
        assert_eq!(legacy_node.hardware, NodeHardware::default());
        assert_eq!(legacy_node.latest_metrics, None);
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
        NodeMetricsResponse::schemas(&mut schemas);

        for (type_name, schema, field_name) in [
            ("AgentHeartbeat", AgentHeartbeat::schema(), "node_id"),
            ("NodeSummary", NodeSummary::schema(), "id"),
            ("InstanceSummary", InstanceSummary::schema(), "node_id"),
            (
                "NodeMetricsResponse",
                NodeMetricsResponse::schema(),
                "node_id",
            ),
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
