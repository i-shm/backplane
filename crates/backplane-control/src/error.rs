//! Error types and Axum [`IntoResponse`] mapping for `backplane-control`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use backplane_domain::ApiErrorBody;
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
            other => Self::internal(other),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}
