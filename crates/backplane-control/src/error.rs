//! Error types and Axum [`IntoResponse`] mapping for `backplane-control`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use backplane_domain::{ApiErrorBody, DomainError, JobStatus, NodeId};
use thiserror::Error;

/// Configuration startup errors.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Required environment variable was absent or empty.
    #[error("missing required environment variable: {name}")]
    MissingEnv {
        /// Environment variable name.
        name: &'static str,
    },
    /// Environment variable value could not be parsed.
    #[error("invalid value for {name}: {reason}")]
    InvalidEnv {
        /// Environment variable name.
        name: &'static str,
        /// Human-readable parse error.
        reason: String,
    },
}

/// SQLite persistence errors.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Another node already owns the requested unique node name.
    #[error("node name '{name}' is already registered to node {existing_node_id}")]
    NodeNameConflict {
        /// Conflicting node name.
        name: String,
        /// Existing owning node UUID string.
        existing_node_id: String,
    },
    /// Domain validation failed for an incoming instance specification.
    #[error(transparent)]
    InvalidSpec(#[from] DomainError),
    /// Referenced node does not exist in inventory.
    #[error("node '{node_id}' was not found")]
    NodeNotFound {
        /// Target node UUID.
        node_id: NodeId,
    },
    /// Referenced instance does not exist (or has already been deleted).
    #[error("instance '{instance_id}' was not found")]
    InstanceNotFound {
        /// Target instance identifier.
        instance_id: String,
    },
    /// Another container or managed instance with the same name already exists on the node.
    #[error("instance '{name}' already exists on node {node_id}")]
    InstanceAlreadyExists {
        /// Target node UUID.
        node_id: NodeId,
        /// Conflicting instance/container name.
        name: String,
    },
    /// Lifecycle mutation was requested against an unmanaged discovered container.
    #[error("instance '{instance_id}' is not managed by Backplane and cannot be mutated")]
    InstanceUnmanaged {
        /// Target unmanaged instance identifier.
        instance_id: String,
    },
    /// Idempotency key was already bound to a different job kind or target.
    #[error("idempotency key '{key}' is already associated with a different job")]
    IdempotencyKeyConflict {
        /// Conflicting idempotency key.
        key: String,
    },
    /// Another pending or running lifecycle job is already active for this instance.
    #[error("instance '{instance_id}' already has an active job '{active_job_id}' in progress")]
    JobAlreadyInProgress {
        /// Target instance identifier.
        instance_id: String,
        /// Identifier of the currently active job.
        active_job_id: String,
    },
    /// Referenced job does not exist.
    #[error("job '{job_id}' was not found")]
    JobNotFound {
        /// Target job identifier.
        job_id: String,
    },
    /// Job result was submitted by a node other than the job's owner.
    #[error("job '{job_id}' belongs to node {expected_node_id}, not {actual_node_id}")]
    JobNodeMismatch {
        /// Target job identifier.
        job_id: String,
        /// Owning node UUID.
        expected_node_id: NodeId,
        /// Reporting node UUID.
        actual_node_id: NodeId,
    },
    /// Job result was submitted for a job that is not currently `running`.
    #[error("job '{job_id}' is in state '{status}' and cannot accept a result")]
    JobNotRunning {
        /// Target job identifier.
        job_id: String,
        /// Current non-running status.
        status: JobStatus,
    },
    /// Referenced session does not exist.
    #[error("session '{session_id}' was not found")]
    SessionNotFound {
        /// Target session identifier.
        session_id: String,
    },
    /// Node already has an active per-node agent credential.
    #[error("node '{node_id}' already has an active agent credential; rotate or revoke it first")]
    NodeCredentialAlreadyExists {
        /// Target node UUID.
        node_id: NodeId,
    },
    /// Referenced node has no matching agent credential.
    #[error("no agent credential found for node '{node_id}'")]
    NodeCredentialNotFound {
        /// Target node UUID.
        node_id: NodeId,
    },
    /// Stored database row failed domain decoding.
    #[error("corrupted database record: {message}")]
    CorruptedRecord {
        /// Diagnostic description of the invalid stored field.
        message: String,
    },
    /// JSON serialization or deserialization error for stored metadata columns.
    #[error("JSON codec error in store: {0}")]
    Json(#[from] serde_json::Error),
    /// Database migration failed.
    #[error("database migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// Underlying SQLx error.
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
}

/// Top-level control-plane server startup/runtime error.
#[derive(Debug, Error)]
pub enum ControlError {
    /// Invalid or incomplete configuration.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Persistence error.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Network listener or I/O error.
    #[error("server I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// HTTP API boundary error rendered as a JSON [`ApiErrorBody`].
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: ApiErrorBody,
}

impl ApiError {
    /// Creates an arbitrary HTTP error with a stable code and message.
    #[must_use]
    pub fn new(status: StatusCode, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ApiErrorBody::new(code, message),
        }
    }

    /// Creates a `400 Bad Request` API error.
    #[must_use]
    pub fn bad_request(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    /// Creates a `401 Unauthorized` API error.
    #[must_use]
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }

    /// Creates a `403 Forbidden` API error.
    #[must_use]
    pub fn forbidden(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    /// Creates a `429 Too Many Requests` API error.
    #[must_use]
    pub fn too_many_requests(message: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", message)
    }

    /// Creates a `404 Not Found` API error.
    #[must_use]
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    /// Creates a `409 Conflict` API error.
    #[must_use]
    pub fn conflict(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }

    /// Creates a `500 Internal Server Error` API error without leaking internals to clients.
    #[must_use]
    pub fn internal(log_context: impl std::fmt::Display) -> Self {
        tracing::error!(error = %log_context, "internal control plane error");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "internal server error",
        )
    }
}

impl From<StoreError> for ApiError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::NodeNameConflict {
                name,
                existing_node_id,
            } => Self::conflict(
                "node_name_conflict",
                format!("node name '{name}' is already registered to node {existing_node_id}"),
            ),
            StoreError::InvalidSpec(domain_err) => {
                Self::bad_request("invalid_instance_spec", domain_err.to_string())
            }
            StoreError::NodeNotFound { node_id } => {
                Self::not_found(format!("node '{node_id}' was not found"))
            }
            StoreError::InstanceNotFound { instance_id } => {
                Self::not_found(format!("instance '{instance_id}' was not found"))
            }
            StoreError::InstanceAlreadyExists { node_id, name } => Self::conflict(
                "instance_already_exists",
                format!("instance '{name}' already exists on node {node_id}"),
            ),
            StoreError::InstanceUnmanaged { instance_id } => Self::conflict(
                "instance_unmanaged",
                format!(
                    "instance '{instance_id}' is not managed by Backplane and cannot be mutated"
                ),
            ),
            StoreError::IdempotencyKeyConflict { key } => Self::conflict(
                "idempotency_conflict",
                format!("idempotency key '{key}' is already used by a different job"),
            ),
            StoreError::JobAlreadyInProgress {
                instance_id,
                active_job_id,
            } => Self::conflict(
                "job_in_progress",
                format!(
                    "instance '{instance_id}' already has an active job '{active_job_id}' in progress"
                ),
            ),
            StoreError::JobNotFound { job_id } => {
                Self::not_found(format!("job '{job_id}' was not found"))
            }
            StoreError::JobNodeMismatch {
                job_id,
                expected_node_id,
                actual_node_id,
            } => Self::conflict(
                "job_node_mismatch",
                format!("job '{job_id}' belongs to node {expected_node_id}, not {actual_node_id}"),
            ),
            StoreError::JobNotRunning { job_id, status } => Self::conflict(
                "job_not_running",
                format!("job '{job_id}' is in state '{status}' and cannot accept a result"),
            ),
            StoreError::SessionNotFound { session_id } => {
                Self::not_found(format!("session '{session_id}' was not found"))
            }
            StoreError::NodeCredentialAlreadyExists { node_id } => Self::conflict(
                "credential_already_exists",
                format!(
                    "node '{node_id}' already has an active agent credential; rotate or revoke it first"
                ),
            ),
            StoreError::NodeCredentialNotFound { node_id } => {
                Self::not_found(format!("no agent credential found for node '{node_id}'"))
            }
            other => Self::internal(other),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}
