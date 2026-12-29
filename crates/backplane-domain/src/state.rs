//! Pure state enums and container-to-instance state mapping.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::DomainError;

/// Lifecycle state of a Hermes instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    /// Instance container exists or is queued but has not started.
    Pending,
    /// Instance container is being provisioned.
    Provisioning,
    /// Instance container is running normally.
    Running,
    /// Instance is running with unhealthy checks, paused, restarting, or in an unknown state.
    Degraded,
    /// Instance container is stopped or exited cleanly.
    Stopped,
    /// Instance container is dead or failed.
    Failed,
    /// Instance container is being removed.
    Deleting,
}

impl InstanceState {
    /// Returns the canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Provisioning => "provisioning",
            Self::Running => "running",
            Self::Degraded => "degraded",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Deleting => "deleting",
        }
    }
}

impl fmt::Display for InstanceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for InstanceState {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(Self::Pending),
            "provisioning" => Ok(Self::Provisioning),
            "running" => Ok(Self::Running),
            "degraded" => Ok(Self::Degraded),
            "stopped" => Ok(Self::Stopped),
            "failed" => Ok(Self::Failed),
            "deleting" => Ok(Self::Deleting),
            _ => Err(DomainError::InvalidInstanceState {
                value: s.to_owned(),
            }),
        }
    }
}

/// Container health check status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    /// Container health check passed.
    Healthy,
    /// Container health check failed.
    Unhealthy,
    /// No health check result is available or data is stale.
    Unknown,
}

impl HealthStatus {
    /// Returns the canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Unhealthy => "unhealthy",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for HealthStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for HealthStatus {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "healthy" => Ok(Self::Healthy),
            "unhealthy" => Ok(Self::Unhealthy),
            "unknown" => Ok(Self::Unknown),
            _ => Err(DomainError::InvalidHealthStatus {
                value: s.to_owned(),
            }),
        }
    }
}

/// Liveness status of a managed node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    /// Node has reported a heartbeat within the freshness window.
    Online,
    /// Node has missed heartbeats beyond the freshness threshold.
    Offline,
    /// Node is reachable but reporting degraded health or runtime issues.
    Degraded,
}

impl NodeStatus {
    /// Returns the canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Offline => "offline",
            Self::Degraded => "degraded",
        }
    }
}

impl fmt::Display for NodeStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NodeStatus {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "online" => Ok(Self::Online),
            "offline" => Ok(Self::Offline),
            "degraded" => Ok(Self::Degraded),
            _ => Err(DomainError::InvalidNodeStatus {
                value: s.to_owned(),
            }),
        }
    }
}

/// Pure deterministic mapping from a Podman container state and optional health to [`InstanceState`].
///
/// Unknown or unrecognized container states map to [`InstanceState::Degraded`] and never panic.
#[must_use]
pub fn map_podman_state(status: &str, health: Option<HealthStatus>) -> InstanceState {
    let normalized = status.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "running" => match health {
            Some(HealthStatus::Unhealthy) => InstanceState::Degraded,
            Some(HealthStatus::Healthy | HealthStatus::Unknown) | None => InstanceState::Running,
        },
        "exited" | "stopped" => InstanceState::Stopped,
        "created" | "configured" | "initialized" => InstanceState::Pending,
        "paused" | "restarting" => InstanceState::Degraded,
        "dead" => InstanceState::Failed,
        "removing" | "deleting" => InstanceState::Deleting,
        _ => InstanceState::Degraded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_podman_states_deterministically() {
        let cases = [
            ("running", None, InstanceState::Running),
            (
                "running",
                Some(HealthStatus::Healthy),
                InstanceState::Running,
            ),
            (
                "running",
                Some(HealthStatus::Unknown),
                InstanceState::Running,
            ),
            (
                "running",
                Some(HealthStatus::Unhealthy),
                InstanceState::Degraded,
            ),
            ("  RUNNING  ", None, InstanceState::Running),
            ("exited", None, InstanceState::Stopped),
            ("stopped", None, InstanceState::Stopped),
            ("created", None, InstanceState::Pending),
            ("configured", None, InstanceState::Pending),
            ("paused", None, InstanceState::Degraded),
            ("restarting", None, InstanceState::Degraded),
            ("dead", None, InstanceState::Failed),
            ("removing", None, InstanceState::Deleting),
            ("unknown_future_state", None, InstanceState::Degraded),
            ("", None, InstanceState::Degraded),
        ];

        for (raw, health, expected) in cases {
            assert_eq!(
                map_podman_state(raw, health),
                expected,
                "status={raw:?}, health={health:?}"
            );
        }
    }

    #[test]
    fn enum_serde_is_snake_case() {
        assert_eq!(
            serde_json::to_string(&InstanceState::Provisioning).expect("serialize InstanceState"),
            "\"provisioning\""
        );
        assert_eq!(
            serde_json::to_string(&HealthStatus::Unhealthy).expect("serialize HealthStatus"),
            "\"unhealthy\""
        );
        assert_eq!(
            serde_json::to_string(&NodeStatus::Offline).expect("serialize NodeStatus"),
            "\"offline\""
        );
    }

    #[test]
    fn state_from_str_roundtrips() {
        for state in [
            InstanceState::Pending,
            InstanceState::Provisioning,
            InstanceState::Running,
            InstanceState::Degraded,
            InstanceState::Stopped,
            InstanceState::Failed,
            InstanceState::Deleting,
        ] {
            let parsed: InstanceState = state
                .as_str()
                .parse()
                .expect("roundtrip InstanceState::from_str");
            assert_eq!(parsed, state);
        }

        assert!("bogus".parse::<InstanceState>().is_err());
        assert!("bogus".parse::<HealthStatus>().is_err());
        assert!("bogus".parse::<NodeStatus>().is_err());
    }
}
