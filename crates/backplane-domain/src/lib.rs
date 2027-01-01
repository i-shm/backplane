//! OS-independent domain types, state mappings, and API contracts for Backplane.

pub mod agent_auth;
pub mod auth;
pub mod error;
pub mod lifecycle;
pub mod model;
pub mod platform;
pub mod state;

pub use agent_auth::{
    AGENT_HEADER_NODE, AGENT_HEADER_NONCE, AGENT_HEADER_SIGNATURE, AGENT_HEADER_TIMESTAMP,
    AGENT_NONCE_DEFAULT_TTL_SECS, AGENT_NONCE_MIN_TTL_SECS, AGENT_TIMESTAMP_SKEW_SECS,
    agent_canonical_string, derive_agent_secret_hash, hmac_sha256, hmac_sha256_hex, sha256,
    sha256_hex, sign_agent_request, sign_agent_request_with_secret_hash,
};
pub use auth::{
    AuditEvent, AuditLogResponse, AuditOutcome, AuthMethod, LoginRequest,
    NodeCredentialIssuedResponse, NodeCredentialStatus, NodeCredentialSummary,
    NodeCredentialsListResponse, Permission, RevokeNodeCredentialsResponse, Role, SessionInfo,
};
/// Re-exported [`chrono`] crate for timestamp types exposed by domain models.
pub use chrono;
pub use error::{ApiErrorBody, ApiErrorDetail, DomainError};
pub use lifecycle::{
    AgentJob, ApplyInstanceResourcesResponse, ArchiveArtifactResult, CreateInstanceJobPayload,
    CreateInstanceRequest, CreateInstanceResponse, DEFAULT_WEBAPP_USERNAME, HERMES_GATEWAY_CMD,
    HERMES_GATEWAY_PORT, HeartbeatAck, InstanceAction, InstanceActionJobPayload,
    InstanceActionRequest, InstanceActionResponse, InstanceManagedFields, InstanceProfile,
    InstanceResources, InstanceSpec, InstanceSpecInput, JobKind, JobResultRequest, JobResultStatus,
    JobStatus, JobSummary, LABEL_COMPUTER_USE_READY, LABEL_DESKTOP_DETAIL, LABEL_DESKTOP_DISPLAY,
    LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID, LABEL_PROFILE, LABEL_URL,
    LABEL_VERSION, MAX_IMAGE_REF_LEN, MAX_INSTANCE_NAME_LEN, MAX_PUBLIC_URL_LEN,
    MAX_WEBAPP_USERNAME_LEN, MIN_HOST_PORT, ProfileResourceDefaults, RemoveInstanceRequest,
    RemoveInstanceResponse, RemoveMode, UpdateInstanceJobPayload, UpdateInstanceRequest,
    UpdateInstanceResourcesRequest, UpdateInstanceResourcesResponse, UpdateInstanceResponse,
    UpdateResourcesJobPayload, WebappCredentials, WebappProvisioning, validate_host_port,
    validate_image_reference, validate_instance_name, validate_public_url,
    validate_webapp_username,
};
pub use model::{
    AgentHeartbeat, DesktopStatus, FleetSnapshot, FleetSummary, InstanceId, InstanceSummary,
    NodeDisk, NodeFacts, NodeGpu, NodeGpuMetric, NodeHardware, NodeId, NodeMetricSample,
    NodeMetricsResponse, NodeSummary, OkResponse, PortMapping, ReportedContainer, ReportedInstance,
    ReportedPlatform,
};
pub use platform::{OsFamily, PlatformCapabilities, RuntimeKind, SupportTier};
pub use state::{HealthStatus, InstanceState, NodeStatus, map_podman_state};
