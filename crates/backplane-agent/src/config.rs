//! CLI arguments and environment configuration for `backplane-agent`.

use std::fmt;
use std::path::{Component, Path, PathBuf};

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

    /// Legacy global Bearer token fallback used when `agent_secret` is not configured.
    #[arg(long, env = "BACKPLANE_AGENT_TOKEN", default_value = "")]
    pub agent_token: String,

    /// Per-node secret token used to sign `/api/v1/agents/*` requests with HMAC-SHA256 headers
    /// (`X-Backplane-Node`, `X-Backplane-Timestamp`, `X-Backplane-Nonce`, `X-Backplane-Signature`).
    ///
    /// Configured via `--agent-secret`, `BACKPLANE_AGENT_SECRET`, or fallback `AGENT_SECRET`
    /// environment variable. When set, takes precedence over legacy `agent_token`.
    #[arg(long, env = "BACKPLANE_AGENT_SECRET")]
    pub agent_secret: Option<String>,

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

    /// Optional root directory where instance archive and export ZIP artifacts are written.
    /// Defaults to `<data_root>/../archives` when omitted.
    #[arg(long, env = "BACKPLANE_ARCHIVE_ROOT")]
    pub archive_root: Option<PathBuf>,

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
            .field(
                "agent_secret",
                &self.agent_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("node_id", &self.node_id)
            .field("node_name", &self.node_name)
            .field("podman_socket", &self.podman_socket)
            .field("data_root", &self.data_root)
            .field("archive_root", &self.archive_root)
            .field("interval_secs", &self.interval_secs)
            .field("ready_timeout_secs", &self.ready_timeout_secs)
            .field("once", &self.once)
            .finish()
    }
}

impl AgentConfig {
    /// Applies environment fallbacks not bound directly to a single clap `env` key
    /// (specifically `AGENT_SECRET` when neither `--agent-secret` nor `BACKPLANE_AGENT_SECRET`
    /// was supplied).
    pub fn apply_env_fallbacks(&mut self) {
        self.apply_env_fallbacks_with(|key| std::env::var(key).ok());
    }

    /// Applies environment fallbacks using a custom lookup closure (useful in unit tests without
    /// mutating process environment variables).
    pub fn apply_env_fallbacks_with<F>(&mut self, lookup: F)
    where
        F: Fn(&str) -> Option<String>,
    {
        if self.effective_agent_secret().is_some() {
            return;
        }
        if let Some(secret) = lookup("AGENT_SECRET")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
        {
            self.agent_secret = Some(secret);
        }
    }

    /// Returns the trimmed per-node agent secret if configured and non-empty.
    #[must_use]
    pub fn effective_agent_secret(&self) -> Option<&str> {
        self.agent_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Returns the trimmed legacy global Bearer token if configured and non-empty.
    #[must_use]
    pub fn effective_agent_token(&self) -> Option<&str> {
        let trimmed = self.agent_token.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Resolves the effective archive root directory.
    ///
    /// Returns [`Self::archive_root`] when explicitly configured; otherwise derives
    /// `<data_root>/../archives` (for example `/home/somhairle/backplane/data/archives`
    /// when `data_root` is `/home/somhairle/backplane/data/instances`).
    #[must_use]
    pub fn resolved_archive_root(&self) -> PathBuf {
        match &self.archive_root {
            Some(root) => root.clone(),
            None => derive_archive_root(&self.data_root),
        }
    }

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

        if self.effective_agent_secret().is_none() && self.effective_agent_token().is_none() {
            return Err(AgentError::InvalidConfig {
                message: "either agent_secret (BACKPLANE_AGENT_SECRET / AGENT_SECRET) or legacy agent_token (BACKPLANE_AGENT_TOKEN) must be configured".to_owned(),
            });
        }

        if self.node_name.trim().is_empty() {
            return Err(AgentError::InvalidConfig {
                message: "node_name must not be empty".to_owned(),
            });
        }

        validate_absolute_clean_path("data_root", &self.data_root)?;

        if let Some(archive_root) = &self.archive_root {
            validate_absolute_clean_path("archive_root", archive_root)?;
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

/// Derives the default archive root `<data_root>/../archives` from a configured `data_root`.
#[must_use]
pub fn derive_archive_root(data_root: &Path) -> PathBuf {
    match data_root.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("archives"),
        _ => data_root.join("archives"),
    }
}

fn validate_absolute_clean_path(field: &str, path: &Path) -> Result<(), AgentError> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(AgentError::InvalidConfig {
            message: format!(
                "{field} '{}' must be an absolute path without '..' components",
                path.display()
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> AgentConfig {
        AgentConfig {
            control_url: "http://127.0.0.1:8080".to_owned(),
            agent_token: "super-secret-agent-token".to_owned(),
            agent_secret: None,
            node_id: Uuid::nil(),
            node_name: "node-01".to_owned(),
            podman_socket: None,
            data_root: PathBuf::from(DEFAULT_DATA_ROOT),
            archive_root: None,
            interval_secs: 10,
            ready_timeout_secs: DEFAULT_READY_TIMEOUT_SECS,
            once: true,
        }
    }

    #[test]
    fn validates_config_and_redacts_token_in_debug() {
        let mut cfg = valid_config();
        cfg.validate().expect("valid config passes");

        let debug = format!("{cfg:?}");
        assert!(!debug.contains("super-secret-agent-token"));
        assert!(debug.contains("[REDACTED]"));

        // Per-node agent_secret works even without legacy agent_token and is redacted in Debug.
        cfg.agent_token = String::new();
        cfg.agent_secret = Some("bpa_per_node_super_secret".to_owned());
        cfg.validate().expect("per-node secret alone is valid");
        let per_node_debug = format!("{cfg:?}");
        assert!(!per_node_debug.contains("bpa_per_node_super_secret"));
        assert!(per_node_debug.contains("[REDACTED]"));
    }

    #[test]
    fn applies_agent_secret_env_fallback_without_overriding_explicit_secret() {
        let mut cfg = valid_config();
        cfg.agent_token = String::new();
        cfg.apply_env_fallbacks_with(|key| {
            (key == "AGENT_SECRET").then(|| "bpa_from_agent_secret_env".to_owned())
        });
        assert_eq!(
            cfg.effective_agent_secret(),
            Some("bpa_from_agent_secret_env")
        );
        cfg.validate().expect("valid after AGENT_SECRET fallback");

        // Explicit secret is preserved over AGENT_SECRET fallback.
        cfg.apply_env_fallbacks_with(|key| {
            (key == "AGENT_SECRET").then(|| "bpa_should_not_override".to_owned())
        });
        assert_eq!(
            cfg.effective_agent_secret(),
            Some("bpa_from_agent_secret_env")
        );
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

        let mut rel_archive = valid_config();
        rel_archive.archive_root = Some(PathBuf::from("relative/archives"));
        assert!(rel_archive.validate().is_err());

        let mut parent_archive = valid_config();
        parent_archive.archive_root = Some(PathBuf::from("/var/lib/backplane/../escape"));
        assert!(parent_archive.validate().is_err());
    }

    #[test]
    fn resolves_default_and_explicit_archive_root() {
        let cfg = valid_config();
        assert_eq!(
            cfg.resolved_archive_root(),
            PathBuf::from("/home/somhairle/backplane/data/archives")
        );

        let mut custom_data = valid_config();
        custom_data.data_root = PathBuf::from("/srv/backplane/data/instances");
        assert_eq!(
            custom_data.resolved_archive_root(),
            PathBuf::from("/srv/backplane/data/archives")
        );

        let mut explicit_archive = custom_data;
        explicit_archive.archive_root = Some(PathBuf::from("/mnt/archives"));
        assert_eq!(
            explicit_archive.resolved_archive_root(),
            PathBuf::from("/mnt/archives")
        );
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
