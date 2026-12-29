//! Typed error hierarchy for `backplane-agent`.

use backplane_platform::PlatformError;
use thiserror::Error;

/// Errors produced during agent startup, container discovery, or heartbeat delivery.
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
    #[error("control plane rejected heartbeat with HTTP {status}: {body}")]
    ControlPlaneRejected {
        /// HTTP status code returned by the control plane.
        status: u16,
        /// Truncated response body for diagnostics.
        body: String,
    },
}

impl AgentError {
    /// Returns `true` when the error represents a transient failure suitable for retry/backoff.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::InvalidConfig { .. } => false,
            Self::Platform(PlatformError::UnsupportedPlatform { .. })
            | Self::Platform(PlatformError::UnsupportedOperation { .. }) => false,
            Self::Platform(_) | Self::Http(_) => true,
            Self::ControlPlaneRejected { status, .. } => *status >= 500 || *status == 429,
        }
    }
}
