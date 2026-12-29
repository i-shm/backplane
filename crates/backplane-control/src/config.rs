//! Environment-driven configuration for `backplane-control` with fail-closed auth validation.

use std::fmt;
use std::net::SocketAddr;

use crate::error::ConfigError;

/// Default HTTP bind address (`127.0.0.1:8080`).
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8080";
/// Default SQLite connection URL (`sqlite://backplane.db`).
pub const DEFAULT_DATABASE_URL: &str = "sqlite://backplane.db";

/// Authentication credentials loaded from environment variables.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthConfig {
    /// HTTP Basic username for console and admin API routes.
    pub admin_user: String,
    /// HTTP Basic password for console and admin API routes.
    pub admin_password: String,
    /// HTTP Bearer token required for node agent heartbeat ingestion.
    pub agent_token: String,
}

impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("admin_user", &self.admin_user)
            .field("admin_password", &"[REDACTED]")
            .field("agent_token", &"[REDACTED]")
            .finish()
    }
}

/// Complete runtime configuration for `backplane-control`.
#[derive(Clone, PartialEq, Eq)]
pub struct ControlConfig {
    /// TCP socket address the HTTP server binds to.
    pub bind_addr: SocketAddr,
    /// SQLite database URL.
    pub database_url: String,
    /// Required pilot authentication configuration.
    pub auth: AuthConfig,
}

impl fmt::Debug for ControlConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlConfig")
            .field("bind_addr", &self.bind_addr)
            .field("database_url", &self.database_url)
            .field("auth", &self.auth)
            .finish()
    }
}

impl ControlConfig {
    /// Loads [`ControlConfig`] from process environment variables, failing closed if auth is missing.
    ///
    /// # Errors
    /// Returns [`ConfigError`] when required auth variables are absent/empty or `BACKPLANE_BIND` is invalid.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Loads [`ControlConfig`] using a custom lookup closure (used in tests without mutating process env).
    ///
    /// # Errors
    /// Returns [`ConfigError`] when required auth variables are absent/empty or `BACKPLANE_BIND` is invalid.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let bind_raw = lookup("BACKPLANE_BIND")
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_BIND_ADDR.to_owned());
        let bind_addr: SocketAddr = bind_raw.parse().map_err(|err| ConfigError::InvalidEnv {
            name: "BACKPLANE_BIND",
            reason: format!("invalid socket address '{bind_raw}': {err}"),
        })?;

        let database_url = lookup("BACKPLANE_DATABASE_URL")
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_DATABASE_URL.to_owned());

        let admin_user = require_non_empty(&lookup, "BACKPLANE_ADMIN_USER")?;
        let admin_password = require_non_empty(&lookup, "BACKPLANE_ADMIN_PASSWORD")?;
        let agent_token = require_non_empty(&lookup, "BACKPLANE_AGENT_TOKEN")?;

        Ok(Self {
            bind_addr,
            database_url,
            auth: AuthConfig {
                admin_user,
                admin_password,
                agent_token,
            },
        })
    }
}

fn require_non_empty<F>(lookup: &F, name: &'static str) -> Result<String, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name)
        .filter(|v| !v.trim().is_empty())
        .ok_or(ConfigError::MissingEnv { name })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup_from<'a>(map: &'a HashMap<&'a str, &'a str>) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| map.get(key).map(|v| (*v).to_owned())
    }

    #[test]
    fn loads_defaults_and_required_auth() {
        let env = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "super-secret-pass"),
            ("BACKPLANE_AGENT_TOKEN", "agent-secret-token"),
        ]);

        let cfg = ControlConfig::from_lookup(lookup_from(&env)).expect("valid config");
        assert_eq!(cfg.bind_addr.to_string(), DEFAULT_BIND_ADDR);
        assert_eq!(cfg.database_url, DEFAULT_DATABASE_URL);
        assert_eq!(cfg.auth.admin_user, "ops");

        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("super-secret-pass"));
        assert!(!debug_str.contains("agent-secret-token"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn fails_closed_when_any_auth_var_missing() {
        for missing in [
            "BACKPLANE_ADMIN_USER",
            "BACKPLANE_ADMIN_PASSWORD",
            "BACKPLANE_AGENT_TOKEN",
        ] {
            let mut env = HashMap::from([
                ("BACKPLANE_ADMIN_USER", "ops"),
                ("BACKPLANE_ADMIN_PASSWORD", "pass"),
                ("BACKPLANE_AGENT_TOKEN", "tok"),
            ]);
            env.remove(missing);

            let err = ControlConfig::from_lookup(lookup_from(&env))
                .expect_err("must fail closed when auth env missing");
            assert!(
                err.to_string().contains(missing),
                "error should name {missing}: {err}"
            );
        }
    }

    #[test]
    fn rejects_invalid_bind_address() {
        let env = HashMap::from([
            ("BACKPLANE_BIND", "not-a-socket-addr"),
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_AGENT_TOKEN", "tok"),
        ]);

        let err =
            ControlConfig::from_lookup(lookup_from(&env)).expect_err("must reject invalid bind");
        assert!(matches!(err, ConfigError::InvalidEnv { .. }));
    }
}
