//! Domain and HTTP API error envelope types.

use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

/// Domain-level parsing and invariant errors.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    /// An unknown instance state string was encountered.
    #[error("invalid instance state: {value}")]
    InvalidInstanceState {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown health status string was encountered.
    #[error("invalid health status: {value}")]
    InvalidHealthStatus {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown node status string was encountered.
    #[error("invalid node status: {value}")]
    InvalidNodeStatus {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown job status string was encountered.
    #[error("invalid job status: {value}")]
    InvalidJobStatus {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown job kind string was encountered.
    #[error("invalid job kind: {value}")]
    InvalidJobKind {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown instance action string was encountered.
    #[error("invalid instance action: {value}")]
    InvalidInstanceAction {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown instance removal mode string was encountered.
    #[error("invalid remove mode: {value}")]
    InvalidRemoveMode {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown instance profile string was encountered.
    #[error("invalid instance profile: {value}")]
    InvalidInstanceProfile {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown RBAC role string was encountered.
    #[error("invalid role: {value}")]
    InvalidRole {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown audit outcome string was encountered.
    #[error("invalid audit outcome: {value}")]
    InvalidAuditOutcome {
        /// The unrecognized input string.
        value: String,
    },
    /// An unknown node credential status string was encountered.
    #[error("invalid node credential status: {value}")]
    InvalidNodeCredentialStatus {
        /// The unrecognized input string.
        value: String,
    },
    /// An instance specification failed domain validation.
    #[error("invalid instance spec field '{field}': {reason}")]
    InvalidInstanceSpec {
        /// Name of the invalid field.
        field: &'static str,
        /// Human-readable explanation of the invariant violation.
        reason: String,
    },
}

/// Stable JSON error response envelope returned by all control-plane API errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ApiErrorBody {
    /// Structured error detail.
    pub error: ApiErrorDetail,
}

/// Inner details of an [`ApiErrorBody`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ApiErrorDetail {
    /// Machine-readable stable error code.
    pub code: String,
    /// Human-readable error summary.
    pub message: String,
    /// Optional additional diagnostic context (never secrets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

impl ApiErrorBody {
    /// Creates an [`ApiErrorBody`] without extra details.
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error: ApiErrorDetail {
                code: code.into(),
                message: message.into(),
                details: None,
            },
        }
    }

    /// Creates an [`ApiErrorBody`] with diagnostic details.
    #[must_use]
    pub fn with_details(
        code: impl Into<String>,
        message: impl Into<String>,
        details: impl Into<String>,
    ) -> Self {
        Self {
            error: ApiErrorDetail {
                code: code.into(),
                message: message.into(),
                details: Some(details.into()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_error_omits_details_when_none() {
        let body = ApiErrorBody::new("unauthorized", "missing credentials");
        let json = serde_json::to_string(&body).expect("serialize ApiErrorBody");
        assert!(
            !json.contains("details"),
            "details should be omitted when None: {json}"
        );
        let roundtrip: ApiErrorBody =
            serde_json::from_str(&json).expect("deserialize ApiErrorBody");
        assert_eq!(roundtrip, body);
    }

    #[test]
    fn api_error_includes_details_when_present() {
        let body = ApiErrorBody::with_details(
            "invalid_request",
            "validation failed",
            "node name cannot be empty",
        );
        let json = serde_json::to_string(&body).expect("serialize ApiErrorBody");
        assert!(json.contains("node name cannot be empty"));
        let roundtrip: ApiErrorBody =
            serde_json::from_str(&json).expect("deserialize ApiErrorBody");
        assert_eq!(roundtrip, body);
    }
}
