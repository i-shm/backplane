//! Environment-driven configuration for `backplane-control` with fail-closed auth validation.

use std::collections::HashSet;
use std::fmt;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};

use backplane_domain::Role;
use serde::Deserialize;

use crate::error::ConfigError;

/// Default HTTP bind address (`127.0.0.1:8080`).
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8080";
/// Default SQLite connection URL (`sqlite://backplane.db`).
pub const DEFAULT_DATABASE_URL: &str = "sqlite://backplane.db";
/// Default root directory where single-node pilot archive/export ZIP artifacts are stored.
pub const DEFAULT_ARCHIVE_ROOT: &str = "/home/somhairle/backplane/data/archives";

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

/// Additional statically configured user credential loaded from `BACKPLANE_USERS` JSON.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct ConfiguredUser {
    /// Unique account username.
    pub username: String,
    /// Account password (redacted in [`fmt::Debug`]).
    pub password: String,
    /// Assigned RBAC role (`owner`, `operator`, `support`, or `viewer`).
    pub role: Role,
}

impl fmt::Debug for ConfiguredUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfiguredUser")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("role", &self.role)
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
    /// Additional role-scoped users loaded from `BACKPLANE_USERS` (optional).
    pub users: Vec<ConfiguredUser>,
    /// Whether legacy HTTP Basic authentication fallback is enabled (default `true`).
    pub allow_basic_auth: bool,
    /// Whether legacy shared global Bearer token authentication (`BACKPLANE_AGENT_TOKEN`) is
    /// accepted for `/api/v1/agents/*` alongside per-node HMAC credentials (default `true`).
    pub allow_legacy_agent_token: bool,
    /// Root directory containing export/archive ZIP artifacts served by `GET /api/v1/jobs/{id}/artifact`.
    ///
    /// In the single-node pilot, `backplane-control` and `backplane-agent` share this directory via
    /// `BACKPLANE_ARCHIVE_ROOT` (or derived as `<BACKPLANE_DATA_ROOT>/../archives`).
    pub archive_root: PathBuf,
}

impl fmt::Debug for ControlConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlConfig")
            .field("bind_addr", &self.bind_addr)
            .field("database_url", &self.database_url)
            .field("auth", &self.auth)
            .field("users", &self.users)
            .field("allow_basic_auth", &self.allow_basic_auth)
            .field("allow_legacy_agent_token", &self.allow_legacy_agent_token)
            .field("archive_root", &self.archive_root)
            .finish()
    }
}

impl ControlConfig {
    /// Loads [`ControlConfig`] from process environment variables, failing closed if auth is missing.
    ///
    /// # Errors
    /// Returns [`ConfigError`] when required auth variables are absent/empty or `BACKPLANE_BIND` /
    /// `BACKPLANE_ARCHIVE_ROOT` is invalid.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Loads [`ControlConfig`] using a custom lookup closure (used in tests without mutating process env).
    ///
    /// # Errors
    /// Returns [`ConfigError`] when required auth variables are absent/empty or `BACKPLANE_BIND` /
    /// `BACKPLANE_ARCHIVE_ROOT` is invalid.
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
        let allow_legacy_agent_token = parse_optional_bool(
            lookup("BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN").as_deref(),
            "BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN",
            true,
        )?;
        let agent_token = if allow_legacy_agent_token {
            require_non_empty(&lookup, "BACKPLANE_AGENT_TOKEN")?
        } else {
            lookup("BACKPLANE_AGENT_TOKEN")
                .map(|v| v.trim().to_owned())
                .unwrap_or_default()
        };

        let users = parse_configured_users(lookup("BACKPLANE_USERS").as_deref(), &admin_user)?;
        let allow_basic_auth = parse_optional_bool(
            lookup("BACKPLANE_ALLOW_BASIC_AUTH").as_deref(),
            "BACKPLANE_ALLOW_BASIC_AUTH",
            true,
        )?;

        let archive_root = resolve_archive_root(
            lookup("BACKPLANE_ARCHIVE_ROOT").as_deref(),
            lookup("BACKPLANE_DATA_ROOT").as_deref(),
        )?;

        Ok(Self {
            bind_addr,
            database_url,
            auth: AuthConfig {
                admin_user,
                admin_password,
                agent_token,
            },
            users,
            allow_basic_auth,
            allow_legacy_agent_token,
            archive_root,
        })
    }
}

fn parse_configured_users(
    raw: Option<&str>,
    bootstrap_admin_user: &str,
) -> Result<Vec<ConfiguredUser>, ConfigError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };

    let parsed: Vec<ConfiguredUser> =
        serde_json::from_str(trimmed).map_err(|err| ConfigError::InvalidEnv {
            name: "BACKPLANE_USERS",
            reason: format!("expected JSON array of {{username, password, role}}: {err}"),
        })?;

    let mut seen = HashSet::with_capacity(parsed.len() + 1);
    seen.insert(bootstrap_admin_user.trim().to_owned());

    let mut validated = Vec::with_capacity(parsed.len());
    for mut user in parsed {
        user.username = user.username.trim().to_owned();
        if user.username.is_empty() {
            return Err(ConfigError::InvalidEnv {
                name: "BACKPLANE_USERS",
                reason: "configured user username must not be empty".to_owned(),
            });
        }
        if user.password.trim().is_empty() {
            return Err(ConfigError::InvalidEnv {
                name: "BACKPLANE_USERS",
                reason: format!(
                    "configured user '{}' password must not be empty",
                    user.username
                ),
            });
        }
        if !seen.insert(user.username.clone()) {
            return Err(ConfigError::InvalidEnv {
                name: "BACKPLANE_USERS",
                reason: format!("duplicate username '{}' in BACKPLANE_USERS", user.username),
            });
        }
        validated.push(user);
    }

    Ok(validated)
}

fn parse_optional_bool(
    raw: Option<&str>,
    name: &'static str,
    default: bool,
) -> Result<bool, ConfigError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default);
    };
    match trimmed.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        other => Err(ConfigError::InvalidEnv {
            name,
            reason: format!("invalid boolean '{other}'; expected true/false or 1/0"),
        }),
    }
}

fn resolve_archive_root(
    explicit_archive_root: Option<&str>,
    data_root: Option<&str>,
) -> Result<PathBuf, ConfigError> {
    if let Some(raw) = explicit_archive_root
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        let path = PathBuf::from(raw);
        validate_root_path("BACKPLANE_ARCHIVE_ROOT", &path)?;
        return Ok(path);
    }

    if let Some(raw) = data_root.map(str::trim).filter(|v| !v.is_empty()) {
        let data_path = PathBuf::from(raw);
        validate_root_path("BACKPLANE_DATA_ROOT", &data_path)?;
        let derived = match data_path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join("archives"),
            _ => data_path.join("archives"),
        };
        return Ok(derived);
    }

    Ok(PathBuf::from(DEFAULT_ARCHIVE_ROOT))
}

fn validate_root_path(name: &'static str, path: &Path) -> Result<(), ConfigError> {
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(ConfigError::InvalidEnv {
            name,
            reason: format!(
                "path '{}' must be an absolute path without '..' components",
                path.display()
            ),
        });
    }
    Ok(())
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
        assert_eq!(cfg.archive_root, PathBuf::from(DEFAULT_ARCHIVE_ROOT));

        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("super-secret-pass"));
        assert!(!debug_str.contains("agent-secret-token"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn resolves_archive_root_from_explicit_env_or_data_root() {
        let env_from_data = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_AGENT_TOKEN", "tok"),
            ("BACKPLANE_DATA_ROOT", "/srv/backplane/data/instances"),
        ]);
        let cfg_data = ControlConfig::from_lookup(lookup_from(&env_from_data))
            .expect("derive archive root from data root");
        assert_eq!(
            cfg_data.archive_root,
            PathBuf::from("/srv/backplane/data/archives")
        );

        let env_explicit = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_AGENT_TOKEN", "tok"),
            ("BACKPLANE_DATA_ROOT", "/srv/backplane/data/instances"),
            ("BACKPLANE_ARCHIVE_ROOT", "/mnt/backups/backplane"),
        ]);
        let cfg_explicit = ControlConfig::from_lookup(lookup_from(&env_explicit))
            .expect("explicit archive root overrides data root");
        assert_eq!(
            cfg_explicit.archive_root,
            PathBuf::from("/mnt/backups/backplane")
        );

        for bad in ["relative/archives", "/srv/backplane/../escape"] {
            let env_bad = HashMap::from([
                ("BACKPLANE_ADMIN_USER", "ops"),
                ("BACKPLANE_ADMIN_PASSWORD", "pass"),
                ("BACKPLANE_AGENT_TOKEN", "tok"),
                ("BACKPLANE_ARCHIVE_ROOT", bad),
            ]);
            let err = ControlConfig::from_lookup(lookup_from(&env_bad))
                .expect_err("must reject invalid archive root");
            assert!(matches!(err, ConfigError::InvalidEnv { .. }));
        }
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

    #[test]
    fn parses_configured_users_and_allow_basic_auth_flag() {
        let env = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_AGENT_TOKEN", "tok"),
            ("BACKPLANE_ALLOW_BASIC_AUTH", "false"),
            (
                "BACKPLANE_USERS",
                r#"[{"username":"alice","password":"alice-secret","role":"operator"},{"username":"bob","password":"bob-secret","role":"viewer"}]"#,
            ),
        ]);

        let cfg = ControlConfig::from_lookup(lookup_from(&env)).expect("valid extended config");
        assert!(!cfg.allow_basic_auth);
        assert_eq!(cfg.users.len(), 2);
        assert_eq!(cfg.users[0].username, "alice");
        assert_eq!(cfg.users[0].role, Role::Operator);
        assert_eq!(cfg.users[1].username, "bob");
        assert_eq!(cfg.users[1].role, Role::Viewer);

        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("alice-secret"));
        assert!(!dbg.contains("bob-secret"));

        let bad_users = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_AGENT_TOKEN", "tok"),
            (
                "BACKPLANE_USERS",
                r#"[{"username":"ops","password":"dup","role":"viewer"}]"#,
            ),
        ]);
        assert!(ControlConfig::from_lookup(lookup_from(&bad_users)).is_err());

        let bad_bool = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_AGENT_TOKEN", "tok"),
            ("BACKPLANE_ALLOW_BASIC_AUTH", "maybe"),
        ]);
        assert!(ControlConfig::from_lookup(lookup_from(&bad_bool)).is_err());

        // Legacy agent token flag defaults to true and can be disabled cleanly without requiring BACKPLANE_AGENT_TOKEN.
        let no_legacy_agent = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN", "false"),
        ]);
        let cfg_no_legacy = ControlConfig::from_lookup(lookup_from(&no_legacy_agent))
            .expect("valid per-node config");
        assert!(!cfg_no_legacy.allow_legacy_agent_token);
        assert!(cfg_no_legacy.auth.agent_token.is_empty());

        let bad_legacy_bool = HashMap::from([
            ("BACKPLANE_ADMIN_USER", "ops"),
            ("BACKPLANE_ADMIN_PASSWORD", "pass"),
            ("BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN", "invalid"),
        ]);
        assert!(ControlConfig::from_lookup(lookup_from(&bad_legacy_bool)).is_err());
    }
}
