//! Error types returned by [`crate::HostPlatform`] and runtime adapters.

use backplane_domain::OsFamily;
use thiserror::Error;

/// Errors originating from platform probing, container runtime I/O, or unsupported operations.
#[derive(Debug, Error)]
pub enum PlatformError {
    /// Host operating system has no active adapter.
    #[error("unsupported platform {os:?}: {reason}")]
    UnsupportedPlatform {
        /// Detected operating system family.
        os: OsFamily,
        /// Explanation of why the platform is unsupported.
        reason: String,
    },
    /// Operation is intentionally unsupported on this platform or phase.
    #[error("unsupported operation '{operation}': {reason}")]
    UnsupportedOperation {
        /// Name of the requested operation.
        operation: String,
        /// Actionable explanation of the limitation.
        reason: String,
    },
    /// Container runtime endpoint could not be reached.
    #[error("container runtime unavailable at {endpoint}: {reason}")]
    RuntimeUnavailable {
        /// Endpoint description (socket path, pipe, or URI).
        endpoint: String,
        /// Underlying failure message.
        reason: String,
    },
    /// Transport or protocol error communicating with the container runtime.
    #[error("runtime transport error: {message}")]
    Transport {
        /// Transport error detail.
        message: String,
    },
    /// Container runtime returned malformed or unexpected data.
    #[error("invalid runtime response: {message}")]
    InvalidResponse {
        /// Parse or validation error detail.
        message: String,
    },
    /// Requested container or platform resource was not found.
    #[error("resource not found: {resource}")]
    NotFound {
        /// Identifier of the missing resource.
        resource: String,
    },
    /// Container failed the Backplane ownership label guard (`backplane.managed=true` and matching `backplane.instance-id`).
    #[error("container '{target}' is not managed by Backplane: {reason}")]
    UnmanagedContainer {
        /// Container name or identifier targeted by the rejected operation.
        target: String,
        /// Specific label mismatch or missing ownership metadata.
        reason: String,
    },
    /// Lifecycle container specification failed platform validation.
    #[error("invalid container specification: {reason}")]
    InvalidSpec {
        /// Validation failure detail.
        reason: String,
    },
    /// Container runtime returned a structured HTTP error response.
    #[error("container runtime API returned HTTP {status}: {message}")]
    RuntimeApiError {
        /// HTTP status code returned by the container runtime.
        status: u16,
        /// Parsed error message from the runtime response.
        message: String,
    },
    /// Underlying filesystem or system I/O error.
    #[error("platform I/O error: {0}")]
    Io(#[from] std::io::Error),
}
