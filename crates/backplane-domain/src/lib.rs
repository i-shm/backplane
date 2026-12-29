//! OS-independent domain types, state mappings, and API contracts for Backplane.

pub mod error;
pub mod model;
pub mod platform;
pub mod state;

pub use error::{ApiErrorBody, ApiErrorDetail, DomainError};
pub use model::{
    AgentHeartbeat, FleetSnapshot, FleetSummary, InstanceId, InstanceSummary, NodeFacts, NodeId,
    NodeSummary, OkResponse, PortMapping, ReportedContainer, ReportedInstance, ReportedPlatform,
};
pub use platform::{OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};
pub use state::{HealthStatus, InstanceState, NodeStatus, map_podman_state};
