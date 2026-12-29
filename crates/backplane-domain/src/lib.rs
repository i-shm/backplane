//! OS-independent domain types, state mappings, and API contracts for Backplane.

pub mod error;
pub mod lifecycle;
pub mod model;
pub mod platform;
pub mod state;

pub use error::{ApiErrorBody, ApiErrorDetail, DomainError};
pub use lifecycle::{
    AgentJob, ArchiveArtifactResult, CreateInstanceJobPayload, CreateInstanceRequest,
    CreateInstanceResponse, HERMES_GATEWAY_CMD, HERMES_GATEWAY_PORT, HeartbeatAck, InstanceAction,
    InstanceActionJobPayload, InstanceActionRequest, InstanceActionResponse, InstanceManagedFields,
    InstanceSpec, InstanceSpecInput, JobKind, JobResultRequest, JobResultStatus, JobStatus,
    JobSummary, LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID, LABEL_URL,
    MAX_INSTANCE_NAME_LEN, MIN_HOST_PORT, RemoveInstanceRequest, RemoveInstanceResponse,
    RemoveMode, validate_host_port, validate_instance_name,
};
pub use model::{
    AgentHeartbeat, FleetSnapshot, FleetSummary, InstanceId, InstanceSummary, NodeFacts, NodeId,
    NodeSummary, OkResponse, PortMapping, ReportedContainer, ReportedInstance, ReportedPlatform,
};
pub use platform::{OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};
pub use state::{HealthStatus, InstanceState, NodeStatus, map_podman_state};
