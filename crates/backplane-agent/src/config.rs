//! CLI arguments and environment configuration for `backplane-agent`.

use std::fmt;
use std::path::{Component, PathBuf};

use clap::Parser;
use uuid::Uuid;

use crate::error::AgentError;

/// Default interval between heartbeats in seconds.
pub const DEFAULT_INTERVAL_SECS: u64 = 10;

/// Maximum exponential backoff delay between failed heartbeat attempts in seconds.
pub const MAX_BACKOFF_SECS: u64 = 60;

/// Default root directory under which Backplane-managed instance volumes are created.
pub const DEFAULT_DATA_ROOT: &str = "/home/somhairle/backplane/data/instances";

/// Default post-start readiness timeout in seconds before create/start/restart jobs fail.
pub const DEFAULT_READY_TIMEOUT_SECS: u64 = 45;

/// Configuration parsed from CLI flags and `BACKPLANE_*` environment variables.
#[derive(Clone, Parser)]
#[command(
    name = "backplane-agent",
    version,
    about = "Backplane node agent: discovers local Hermes containers, reports heartbeats, and executes typed lifecycle jobs"
)]
pub struct AgentConfig {
    /// Base URL of the Backplane control plane (for example `http://127.0.0.1:8080`).
    #[arg(long, env = "BACKPLANE_CONTROL_URL")]
    pub control_url: String,

    /// Bearer token used to authenticate heartbeat and job-result requests to the control plane.
    #[arg(long, env = "BACKPLANE_AGENT_TOKEN")]
    pub agent_token: String,

    /// Stable UUID identifying this node.
    #[arg(long, env = "BACKPLANE_NODE_ID")]
    pub node_id: Uuid,

    /// Unique human-readable name for this node.
    #[arg(long, env = "BACKPLANE_NODE_NAME")]
    pub node_name: String,

    /// Optional explicit Podman Unix socket path override.
    #[arg(long, env = "BACKPLANE_PODMAN_SOCKET")]
    pub podman_socket: Option<PathBuf>,

    /// Root directory under which managed instance data volumes are allowed.
    #[arg(long, env = "BACKPLANE_DATA_ROOT", default_value = DEFAULT_DATA_ROOT)]
    pub data_root: PathBuf,

    /// Interval in seconds between consecutive heartbeats.
    #[arg(long, env = "BACKPLANE_INTERVAL_SECS", default_value_t = DEFAULT_INTERVAL_SECS)]
    pub interval_secs: u64,

    /// Maximum seconds to wait for a started or restarted instance to pass readiness checks.
    #[arg(
        long,
        env = "BACKPLANE_READY_TIMEOUT_SECS",
        default_value_t = DEFAULT_READY_TIMEOUT_SECS
    )]
    pub ready_timeout_secs: u64,

    /// Send a single heartbeat, execute any returned jobs, report results, and exit (non-zero on failure).
    #[arg(long, default_value_t = false)]
    pub once: bool,
}

impl fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentConfig")
            .field("control_url", &self.control_url)
            .field("agent_token", &"[REDACTED]")
            .field("node_id", &self.node_id)
            .field("node_name", &self.node_name)
            .field("podman_socket", &self.podman_socket)
            .field("data_root", &self.data_root)
            .field("interval_secs", &self.interval_secs)
            .field("ready_timeout_secs", &self.ready_timeout_secs)
            .field("once", &self.once)
            .finish()
    }
}

impl AgentConfig {
    /// Validates required fields and value ranges before starting the agent loop.
    ///
    /// # Errors
    /// Returns [`AgentError::InvalidConfig`] when any required field is empty or malformed.
    pub fn validate(&self) -> Result<(), AgentError> {
        let trimmed_url = self.control_url.trim();
        let parsed = reqwest::Url::parse(trimmed_url).map_err(|err| AgentError::InvalidConfig {
            message: format!("invalid control_url '{trimmed_url}': {err}"),
        })?;

        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err(AgentError::InvalidConfig {
                message: format!(
                    "control_url must use http or https scheme, got '{}'",
                    parsed.scheme()
                ),
            });
        }

        if self.agent_token.trim().is_empty() {
            return Err(AgentError::InvalidConfig {
                message: "agent_token must not be empty".to_owned(),
            });
        }

        if self.node_name.trim().is_empty() {
            return Err(AgentError::InvalidConfig {
                message: "node_name must not be empty".to_owned(),
            });
        }

        if !self.data_root.is_absolute()
            || self
                .data_root
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return Err(AgentError::InvalidConfig {
                message: format!(
                    "data_root '{}' must be an absolute path without '..' components",
                    self.data_root.display()
                ),
            });
        }

        if self.interval_secs == 0 {
            return Err(AgentError::InvalidConfig {
                message: "interval_secs must be at least 1".to_owned(),
            });
        }

        if self.ready_timeout_secs == 0 {
            return Err(AgentError::InvalidConfig {
                message: "ready_timeout_secs must be at least 1".to_owned(),
            });
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> AgentConfig {
        AgentConfig {
            control_url: "http://127.0.0.1:8080".to_owned(),
            agent_token: "super-secret-agent-token".to_owned(),
            node_id: Uuid::nil(),
            node_name: "node-01".to_owned(),
            podman_socket: None,
            data_root: PathBuf::from(DEFAULT_DATA_ROOT),
            interval_secs: 10,
            ready_timeout_secs: DEFAULT_READY_TIMEOUT_SECS,
            once: true,
        }
    }

    #[test]
    fn validates_config_and_redacts_token_in_debug() {
        let cfg = valid_config();
        cfg.validate().expect("valid config passes");

        let debug = format!("{cfg:?}");
        assert!(!debug.contains("super-secret-agent-token"));
        assert!(debug.contains("[REDACTED]"));
    }

    #[test]
    fn rejects_invalid_url_empty_token_empty_name_bad_data_root_or_zero_interval() {
        let mut bad_url = valid_config();
        bad_url.control_url = "ftp://example.com".to_owned();
        assert!(bad_url.validate().is_err());

        let mut empty_token = valid_config();
        empty_token.agent_token = "   ".to_owned();
        assert!(empty_token.validate().is_err());

        let mut empty_name = valid_config();
        empty_name.node_name = String::new();
        assert!(empty_name.validate().is_err());

        let mut rel_root = valid_config();
        rel_root.data_root = PathBuf::from("relative/instances");
        assert!(rel_root.validate().is_err());

        let mut parent_root = valid_config();
        parent_root.data_root = PathBuf::from("/var/lib/backplane/../escape");
        assert!(parent_root.validate().is_err());

        let mut zero_interval = valid_config();
        zero_interval.interval_secs = 0;
        assert!(zero_interval.validate().is_err());

        let mut zero_ready_timeout = valid_config();
        zero_ready_timeout.ready_timeout_secs = 0;
        assert!(zero_ready_timeout.validate().is_err());
    }

    #[test]
    fn ready_timeout_flag_defaults_to_45_and_accepts_override() {
        let parsed = AgentConfig::try_parse_from([
            "backplane-agent",
            "--control-url",
            "http://127.0.0.1:8080",
            "--agent-token",
            "tok",
            "--node-id",
            "00000000-0000-0000-0000-000000000000",
            "--node-name",
            "node-01",
            "--ready-timeout-secs",
            "12",
        ])
        .expect("parse CLI args");
        assert_eq!(parsed.ready_timeout_secs, 12);
        assert_eq!(DEFAULT_READY_TIMEOUT_SECS, 45);
    }
}
