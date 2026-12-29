//! Typed error hierarchy for `backplane-agent`.

use backplane_platform::PlatformError;
use thiserror::Error;

/// Errors produced during agent startup, container discovery, heartbeat delivery, or job execution.
#[derive(Debug, Error)]
pub enum AgentError {
    /// Invalid CLI flag or environment configuration.
    #[error("invalid agent configuration: {message}")]
    InvalidConfig {
        /// Validation failure explanation.
        message: String,
    },
    /// Failure probing host facts or querying the container runtime.
    #[error("platform error: {0}")]
    Platform(#[from] PlatformError),
    /// HTTP client construction or network transport failure.
    #[error("control-plane transport error: {0}")]
    Http(#[from] reqwest::Error),
    /// Control plane returned a non-2xx HTTP status code.
    #[error("control plane rejected request with HTTP {status}: {body}")]
    ControlPlaneRejected {
        /// HTTP status code returned by the control plane.
        status: u16,
        /// Truncated response body for diagnostics.
        body: String,
    },
    /// Control plane returned a malformed 2xx response payload.
    #[error("invalid control-plane response: {message}")]
    InvalidResponse {
        /// Diagnostic parse error message.
        message: String,
    },
    /// One or more jobs executed during `--once` mode failed (after reporting failure to control plane).
    #[error("job '{job_id}' failed: {reason}")]
    JobFailed {
        /// Failed job identifier.
        job_id: String,
        /// Error message reported for the failed job.
        reason: String,
    },
}

impl AgentError {
    /// Returns `true` when the error represents a transient failure suitable for retry/backoff.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::InvalidConfig { .. } | Self::InvalidResponse { .. } | Self::JobFailed { .. } => {
                false
            }
            Self::Platform(PlatformError::UnsupportedPlatform { .. })
            | Self::Platform(PlatformError::UnsupportedOperation { .. }) => false,
            Self::Platform(_) | Self::Http(_) => true,
            Self::ControlPlaneRejected { status, .. } => *status >= 500 || *status == 429,
        }
    }
}
