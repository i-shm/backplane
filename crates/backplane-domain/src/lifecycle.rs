//! Declarative managed-instance specifications, lifecycle actions, and durable job contracts.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path};
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::DomainError;
use crate::model::{InstanceId, InstanceSummary, NodeId};

/// Container label key marking a container as owned and mutable by Backplane.
pub const LABEL_MANAGED: &str = "backplane.managed";

/// Expected value of [`LABEL_MANAGED`] for Backplane-managed containers.
pub const LABEL_MANAGED_TRUE: &str = "true";

/// Container label key storing the deterministic Backplane instance ID (`<node_id>:<name>`).
pub const LABEL_INSTANCE_ID: &str = "backplane.instance-id";

/// Container label key storing the owning node UUID.
pub const LABEL_NODE_ID: &str = "backplane.node-id";

/// Container label key storing an optional external HTTPS URL for the instance.
pub const LABEL_URL: &str = "backplane.url";

/// Container label key storing the instance profile (`headless` or `desktop`).
pub const LABEL_PROFILE: &str = "backplane.profile";

/// Container label key storing an explicit Backplane/Hermes version override.
pub const LABEL_VERSION: &str = "backplane.version";

/// Container label key storing an optional desktop display identifier (for example `:99`).
pub const LABEL_DESKTOP_DISPLAY: &str = "backplane.desktop.display";

/// Container label key indicating whether computer-use automation is verified ready (`true`).
pub const LABEL_COMPUTER_USE_READY: &str = "backplane.desktop.computer-use-ready";

/// Container label key storing an optional human-readable desktop runtime status detail.
pub const LABEL_DESKTOP_DETAIL: &str = "backplane.desktop.detail";

/// Maximum allowed length for a container image reference.
pub const MAX_IMAGE_REF_LEN: usize = 512;

/// Maximum allowed length for a public Hermes webapp URL.
pub const MAX_PUBLIC_URL_LEN: usize = 2048;

/// Maximum allowed length for a Hermes webapp username.
pub const MAX_WEBAPP_USERNAME_LEN: usize = 64;

/// Default Hermes webapp username when auto-provisioning is enabled and no username is supplied.
pub const DEFAULT_WEBAPP_USERNAME: &str = "admin";

const fn default_create_instance_profile() -> InstanceProfile {
    InstanceProfile::Desktop
}

const fn default_provision_webapp() -> bool {
    true
}

/// Suggested default resource limits associated with an [`InstanceProfile`].
///
/// Explicit values provided by callers always take precedence over these defaults.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ProfileResourceDefaults {
    /// Suggested container memory limit in bytes.
    pub memory_bytes: u64,
    /// Suggested container CPU quota in fractional cores.
    pub cpus: f64,
    /// Suggested `/dev/shm` size limit in bytes.
    pub shm_bytes: u64,
    /// Suggested container PID limit (`PidsLimit`).
    pub pids_limit: i64,
}

/// Operational runtime profile for a Hermes instance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstanceProfile {
    /// Headless Hermes gateway runtime without desktop/GUI services.
    #[default]
    Headless,
    /// Desktop-capable Hermes runtime profile with GUI/computer-use support.
    Desktop,
}

impl InstanceProfile {
    /// Returns the canonical snake_case wire and storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Headless => "headless",
            Self::Desktop => "desktop",
        }
    }

    /// Returns suggested default resource limits for this profile.
    ///
    /// Explicit resource values supplied in [`CreateInstanceRequest`] or
    /// [`UpdateInstanceResourcesRequest`] always remain authoritative.
    #[must_use]
    pub const fn suggested_resources(self) -> ProfileResourceDefaults {
        match self {
            Self::Headless => ProfileResourceDefaults {
                memory_bytes: 2 * 1024 * 1024 * 1024,
                cpus: 1.0,
                shm_bytes: 64 * 1024 * 1024,
                pids_limit: 256,
            },
            Self::Desktop => ProfileResourceDefaults {
                memory_bytes: 4 * 1024 * 1024 * 1024,
                cpus: 2.0,
                shm_bytes: 512 * 1024 * 1024,
                pids_limit: 512,
            },
        }
    }
}

impl fmt::Display for InstanceProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for InstanceProfile {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "headless" => Ok(Self::Headless),
            "desktop" => Ok(Self::Desktop),
            _ => Err(DomainError::InvalidInstanceProfile {
                value: s.to_owned(),
            }),
        }
    }
}

/// Resource limit specification stored on a managed [`InstanceSpec`].
///
/// `memory_bytes`, `cpus`, `shm_bytes`, and `pids_limit` are enforced by Podman when creating or
/// recreating a container (such as during an image update). `disk_bytes` is validated and stored as
/// advisory metadata only: rootless Podman cannot enforce per-volume disk quotas without host
/// filesystem quota support.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct InstanceResources {
    /// Optional container memory limit in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional container CPU quota in fractional cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional `/dev/shm` size limit in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional container PID limit (`PidsLimit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
    /// Optional advisory disk budget in bytes (metadata only; not enforced by rootless Podman).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
}

/// Internal Hermes gateway TCP port exposed inside each instance container.
pub const HERMES_GATEWAY_PORT: u16 = 9120;

/// Explicit container command for Backplane-managed Hermes gateway instances.
///
/// Hermes images default to the interactive `hermes` CLI when no `Cmd` is passed, which exits
/// immediately in non-TTY containers. The agent passes this command explicitly in
/// `CreateContainerSpec` so the headless gateway starts on [`HERMES_GATEWAY_PORT`].
pub const HERMES_GATEWAY_CMD: &[&str] = &["gateway", "run"];

/// Minimum allowed host port for managed Hermes instances (non-privileged TCP ports).
pub const MIN_HOST_PORT: u16 = 1024;

/// Maximum allowed length of a managed instance name (`[a-z0-9][a-z0-9-]{0,30}`).
pub const MAX_INSTANCE_NAME_LEN: usize = 31;

/// Managed lifecycle metadata attached to a Backplane-managed instance.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct InstanceManagedFields {
    /// Whether Backplane owns and may mutate this container.
    #[serde(default)]
    pub managed: bool,
    /// Target lifecycle state requested by the control plane (for example `running`, `stopped`, `deleted`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desired_state: Option<String>,
    /// Monotonic declarative spec revision number (`0` for unmanaged discovered containers).
    #[serde(default)]
    pub revision: u32,
    /// Identifier of the most recent lifecycle job affecting this instance, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_job_id: Option<String>,
}

/// Request payload for `POST /api/v1/instances` describing a new managed Hermes instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateInstanceRequest {
    /// Container and instance name (`[a-z0-9][a-z0-9-]{0,30}`).
    pub name: String,
    /// Target node UUID that will host the container.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Container image reference to run.
    pub image: String,
    /// Host TCP port bound on `127.0.0.1` and forwarded to container port `9120`.
    pub host_port: u16,
    /// Operational runtime profile (`headless` or `desktop`; defaults to `desktop` on create).
    #[serde(default = "default_create_instance_profile")]
    pub profile: InstanceProfile,
    /// Optional external HTTP/HTTPS URL configured for the Hermes webapp and `backplane.url` label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    /// Optional Hermes webapp login username (defaults to `"admin"` when webapp provisioning is enabled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webapp_username: Option<String>,
    /// Whether to auto-provision Hermes webapp configuration and one-time credentials on create (defaults to `true`).
    #[serde(default = "default_provision_webapp")]
    pub provision_webapp: bool,
    /// Optional host data directory (relative to or strictly under the agent data root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
    /// Optional container memory limit in bytes (overrides profile suggestion when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional container CPU quota in fractional cores (for example `1.5`; overrides profile suggestion when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional `/dev/shm` size limit in bytes (overrides profile suggestion when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional container PID limit (`PidsLimit`; overrides profile suggestion when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
    /// Optional advisory disk budget in bytes (validated and stored as metadata only; not enforced by rootless Podman).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
    /// Optional deterministic environment variables injected into the container.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// Input alias for constructing a validated [`InstanceSpec`].
pub type InstanceSpecInput = CreateInstanceRequest;

/// Validated, normalized declarative specification stored for a managed instance revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct InstanceSpec {
    /// Validated container and instance name (`[a-z0-9][a-z0-9-]{0,30}`).
    pub name: String,
    /// Target node UUID that hosts the container.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Validated container image reference.
    pub image: String,
    /// Validated host TCP port (`1024..=65535`).
    pub host_port: u16,
    /// Operational runtime profile (`headless` or `desktop`; defaults to `headless` for legacy specs).
    #[serde(default)]
    pub profile: InstanceProfile,
    /// Optional validated external HTTP/HTTPS URL configured for the Hermes webapp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    /// Optional validated host data directory override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
    /// Optional container memory limit in bytes (strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional container CPU quota in fractional cores (finite and strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional `/dev/shm` size limit in bytes (strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional container PID limit (`PidsLimit`; strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
    /// Optional advisory disk budget in bytes (metadata only; strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
    /// Validated environment variables injected into the container.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl InstanceSpec {
    /// Validates and normalizes an [`InstanceSpecInput`] into an [`InstanceSpec`].
    ///
    /// Explicit resource fields remain authoritative. Omitted `memory_bytes`, `cpus`, `shm_bytes`,
    /// and `pids_limit` fields are populated from [`InstanceProfile::suggested_resources`];
    /// `disk_bytes` is never defaulted because rootless Podman cannot enforce per-volume disk
    /// quotas.
    ///
    /// # Errors
    /// Returns [`DomainError::InvalidInstanceSpec`] if any field violates domain invariants.
    pub fn from_input(input: InstanceSpecInput) -> Result<Self, DomainError> {
        let name = input.name.trim().to_owned();
        validate_instance_name(&name)?;

        let image = validate_image_reference(&input.image)?;
        validate_host_port(input.host_port)?;

        let public_url = match input.public_url {
            Some(raw) => Some(validate_public_url(&raw)?),
            None => None,
        };

        if let Some(raw_username) = input.webapp_username.as_deref() {
            let _ = validate_webapp_username(raw_username)?;
        }

        let data_dir = match input.data_dir {
            Some(raw) => {
                let trimmed = raw.trim().to_owned();
                if trimmed.is_empty() {
                    None
                } else {
                    validate_data_dir_syntax(&trimmed)?;
                    Some(trimmed)
                }
            }
            None => None,
        };

        validate_resource_limits(
            input.memory_bytes,
            input.cpus,
            input.shm_bytes,
            input.pids_limit,
            input.disk_bytes,
        )?;

        for (key, value) in &input.env {
            if key.trim().is_empty() || key.contains('=') || key.contains('\0') {
                return Err(DomainError::InvalidInstanceSpec {
                    field: "env",
                    reason: format!("invalid environment variable name: {key:?}"),
                });
            }
            if value.contains('\0') {
                return Err(DomainError::InvalidInstanceSpec {
                    field: "env",
                    reason: format!("environment variable '{key}' value contains a NUL byte"),
                });
            }
        }

        let defaults = input.profile.suggested_resources();

        Ok(Self {
            name,
            node_id: input.node_id,
            image,
            host_port: input.host_port,
            profile: input.profile,
            public_url,
            data_dir,
            memory_bytes: input.memory_bytes.or(Some(defaults.memory_bytes)),
            cpus: input.cpus.or(Some(defaults.cpus)),
            shm_bytes: input.shm_bytes.or(Some(defaults.shm_bytes)),
            pids_limit: input.pids_limit.or(Some(defaults.pids_limit)),
            disk_bytes: input.disk_bytes,
            env: input.env,
        })
    }

    /// Re-validates an existing [`InstanceSpec`] (for example after deserializing a job payload).
    ///
    /// # Errors
    /// Returns [`DomainError::InvalidInstanceSpec`] if any field is invalid.
    pub fn validate(&self) -> Result<(), DomainError> {
        let input = InstanceSpecInput {
            name: self.name.clone(),
            node_id: self.node_id,
            image: self.image.clone(),
            host_port: self.host_port,
            profile: self.profile,
            public_url: self.public_url.clone(),
            webapp_username: None,
            provision_webapp: false,
            data_dir: self.data_dir.clone(),
            memory_bytes: self.memory_bytes,
            cpus: self.cpus,
            shm_bytes: self.shm_bytes,
            pids_limit: self.pids_limit,
            disk_bytes: self.disk_bytes,
            env: self.env.clone(),
        };
        let _ = Self::from_input(input)?;
        Ok(())
    }

    /// Computes the deterministic [`InstanceId`] for this specification.
    #[must_use]
    pub fn instance_id(&self) -> InstanceId {
        InstanceId::deterministic(self.node_id, &self.name)
    }

    /// Extracts the persisted resource limits from this specification.
    #[must_use]
    pub fn resources(&self) -> InstanceResources {
        InstanceResources {
            memory_bytes: self.memory_bytes,
            cpus: self.cpus,
            shm_bytes: self.shm_bytes,
            pids_limit: self.pids_limit,
            disk_bytes: self.disk_bytes,
        }
    }

    /// Returns a cloned specification with patched resource fields validated and applied.
    ///
    /// Omitted (`None`) fields in `patch` preserve their existing values in `self`.
    ///
    /// # Errors
    /// Returns [`DomainError::InvalidInstanceSpec`] if the patch is empty or any resulting field
    /// violates domain invariants.
    pub fn with_resources(
        &self,
        patch: &UpdateInstanceResourcesRequest,
    ) -> Result<Self, DomainError> {
        if patch.is_empty() {
            return Err(DomainError::InvalidInstanceSpec {
                field: "resources",
                reason: "at least one resource limit field must be provided".to_owned(),
            });
        }

        validate_resource_limits(
            patch.memory_bytes,
            patch.cpus,
            patch.shm_bytes,
            patch.pids_limit,
            patch.disk_bytes,
        )?;

        let mut updated = self.clone();
        if let Some(memory_bytes) = patch.memory_bytes {
            updated.memory_bytes = Some(memory_bytes);
        }
        if let Some(cpus) = patch.cpus {
            updated.cpus = Some(cpus);
        }
        if let Some(shm_bytes) = patch.shm_bytes {
            updated.shm_bytes = Some(shm_bytes);
        }
        if let Some(pids_limit) = patch.pids_limit {
            updated.pids_limit = Some(pids_limit);
        }
        if let Some(disk_bytes) = patch.disk_bytes {
            updated.disk_bytes = Some(disk_bytes);
        }
        updated.validate()?;
        Ok(updated)
    }
}

impl TryFrom<InstanceSpecInput> for InstanceSpec {
    type Error = DomainError;

    fn try_from(value: InstanceSpecInput) -> Result<Self, Self::Error> {
        Self::from_input(value)
    }
}

/// Validates a managed instance name against `[a-z0-9][a-z0-9-]{0,30}`.
///
/// # Errors
/// Returns [`DomainError::InvalidInstanceSpec`] if the name does not match the pattern.
pub fn validate_instance_name(name: &str) -> Result<(), DomainError> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_INSTANCE_NAME_LEN {
        return Err(DomainError::InvalidInstanceSpec {
            field: "name",
            reason: format!(
                "name must be between 1 and {MAX_INSTANCE_NAME_LEN} ASCII lowercase alphanumeric/hyphen characters"
            ),
        });
    }

    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err(DomainError::InvalidInstanceSpec {
            field: "name",
            reason: "name must start with an ASCII lowercase letter or digit".to_owned(),
        });
    }

    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(DomainError::InvalidInstanceSpec {
            field: "name",
            reason: "name may contain only ASCII lowercase letters, digits, and hyphens".to_owned(),
        });
    }

    Ok(())
}

/// Validates a container image reference (tag and/or digest syntax).
///
/// # Errors
/// Returns [`DomainError::InvalidInstanceSpec`] if the image reference is empty, overly long,
/// contains whitespace/control bytes, or has a malformed digest suffix.
pub fn validate_image_reference(raw: &str) -> Result<String, DomainError> {
    let image = raw.trim();
    if image.is_empty() {
        return Err(DomainError::InvalidInstanceSpec {
            field: "image",
            reason: "image must not be empty".to_owned(),
        });
    }
    if image.len() > MAX_IMAGE_REF_LEN {
        return Err(DomainError::InvalidInstanceSpec {
            field: "image",
            reason: format!("image must be at most {MAX_IMAGE_REF_LEN} bytes"),
        });
    }
    if image
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\0')
    {
        return Err(DomainError::InvalidInstanceSpec {
            field: "image",
            reason: "image must not contain whitespace, control characters, or NUL bytes"
                .to_owned(),
        });
    }
    if image.starts_with('/')
        || image.starts_with('-')
        || image.starts_with(':')
        || image.starts_with('@')
    {
        return Err(DomainError::InvalidInstanceSpec {
            field: "image",
            reason: "image must start with a valid repository or registry component".to_owned(),
        });
    }
    if let Some((repo_part, digest_part)) = image.split_once('@') {
        if repo_part.is_empty() || digest_part.is_empty() {
            return Err(DomainError::InvalidInstanceSpec {
                field: "image",
                reason: "image digest reference must contain both name and digest".to_owned(),
            });
        }
        let Some((algo, hex)) = digest_part.split_once(':') else {
            return Err(DomainError::InvalidInstanceSpec {
                field: "image",
                reason: "image digest must have '<algorithm>:<hex>' format".to_owned(),
            });
        };
        let algo_ok = !algo.is_empty()
            && algo.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'+' | b'.' | b'_' | b'-')
            });
        let hex_ok = !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
        if !algo_ok || !hex_ok {
            return Err(DomainError::InvalidInstanceSpec {
                field: "image",
                reason: "image digest contains invalid algorithm or hex characters".to_owned(),
            });
        }
    }
    Ok(image.to_owned())
}

fn validate_resource_limits(
    memory_bytes: Option<u64>,
    cpus: Option<f64>,
    shm_bytes: Option<u64>,
    pids_limit: Option<i64>,
    disk_bytes: Option<u64>,
) -> Result<(), DomainError> {
    if memory_bytes == Some(0) {
        return Err(DomainError::InvalidInstanceSpec {
            field: "memory_bytes",
            reason: "memory_bytes must be greater than zero".to_owned(),
        });
    }

    if cpus.is_some_and(|c| !c.is_finite() || c <= 0.0) {
        return Err(DomainError::InvalidInstanceSpec {
            field: "cpus",
            reason: "cpus must be a finite number greater than zero".to_owned(),
        });
    }

    if shm_bytes == Some(0) {
        return Err(DomainError::InvalidInstanceSpec {
            field: "shm_bytes",
            reason: "shm_bytes must be greater than zero".to_owned(),
        });
    }

    if pids_limit.is_some_and(|p| p <= 0) {
        return Err(DomainError::InvalidInstanceSpec {
            field: "pids_limit",
            reason: "pids_limit must be greater than zero".to_owned(),
        });
    }

    if disk_bytes == Some(0) {
        return Err(DomainError::InvalidInstanceSpec {
            field: "disk_bytes",
            reason: "disk_bytes must be greater than zero".to_owned(),
        });
    }

    Ok(())
}

/// Validates a managed instance host port is within `1024..=65535`.
///
/// # Errors
/// Returns [`DomainError::InvalidInstanceSpec`] if `host_port` is below `1024`.
pub fn validate_host_port(host_port: u16) -> Result<(), DomainError> {
    if host_port < MIN_HOST_PORT {
        return Err(DomainError::InvalidInstanceSpec {
            field: "host_port",
            reason: format!("host_port must be within {MIN_HOST_PORT}..=65535, got {host_port}"),
        });
    }
    Ok(())
}

/// Validates an external Hermes webapp URL (`http://` or `https://` with non-empty host).
///
/// # Errors
/// Returns [`DomainError::InvalidInstanceSpec`] if the URL is empty, overly long, contains
/// whitespace/control characters, uses a non-HTTP(S) scheme, embeds credentials, or lacks a host.
pub fn validate_public_url(raw: &str) -> Result<String, DomainError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DomainError::InvalidInstanceSpec {
            field: "public_url",
            reason: "public_url must not be empty".to_owned(),
        });
    }
    if trimmed.len() > MAX_PUBLIC_URL_LEN {
        return Err(DomainError::InvalidInstanceSpec {
            field: "public_url",
            reason: format!("public_url must be at most {MAX_PUBLIC_URL_LEN} bytes"),
        });
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\0')
    {
        return Err(DomainError::InvalidInstanceSpec {
            field: "public_url",
            reason: "public_url must not contain whitespace, control characters, or NUL bytes"
                .to_owned(),
        });
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(DomainError::InvalidInstanceSpec {
            field: "public_url",
            reason: "public_url must use http:// or https:// scheme".to_owned(),
        });
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "http" && scheme_lower != "https" {
        return Err(DomainError::InvalidInstanceSpec {
            field: "public_url",
            reason: format!("public_url must use http or https scheme, got '{scheme}'"),
        });
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.starts_with(':') || authority.contains('@') {
        return Err(DomainError::InvalidInstanceSpec {
            field: "public_url",
            reason: "public_url must include a valid host without embedded credentials".to_owned(),
        });
    }
    Ok(format!("{scheme_lower}://{rest}"))
}

/// Validates a Hermes webapp login username.
///
/// # Errors
/// Returns [`DomainError::InvalidInstanceSpec`] if the username is empty, overly long, or
/// contains whitespace, control characters, NUL bytes, or colons.
pub fn validate_webapp_username(raw: &str) -> Result<String, DomainError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DomainError::InvalidInstanceSpec {
            field: "webapp_username",
            reason: "webapp_username must not be empty".to_owned(),
        });
    }
    if trimmed.len() > MAX_WEBAPP_USERNAME_LEN {
        return Err(DomainError::InvalidInstanceSpec {
            field: "webapp_username",
            reason: format!("webapp_username must be at most {MAX_WEBAPP_USERNAME_LEN} bytes"),
        });
    }
    if trimmed
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\0' || c == ':')
    {
        return Err(DomainError::InvalidInstanceSpec {
            field: "webapp_username",
            reason: "webapp_username must not contain whitespace, control characters, or ':'"
                .to_owned(),
        });
    }
    Ok(trimmed.to_owned())
}

fn validate_data_dir_syntax(raw: &str) -> Result<(), DomainError> {
    if raw.contains('\0') {
        return Err(DomainError::InvalidInstanceSpec {
            field: "data_dir",
            reason: "data_dir must not contain NUL bytes".to_owned(),
        });
    }
    if Path::new(raw)
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(DomainError::InvalidInstanceSpec {
            field: "data_dir",
            reason: "data_dir must not contain parent directory ('..') traversal".to_owned(),
        });
    }
    Ok(())
}

/// Durable execution state of a lifecycle job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Queued and waiting to be claimed by the target node agent.
    Pending,
    /// Claimed by the target node agent and currently executing.
    Running,
    /// Completed successfully.
    Succeeded,
    /// Terminated with an error.
    Failed,
}

impl JobStatus {
    /// Returns the canonical snake_case wire and storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    /// Returns `true` when the job has reached a terminal state.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed)
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobStatus {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(Self::Pending),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            _ => Err(DomainError::InvalidJobStatus {
                value: s.to_owned(),
            }),
        }
    }
}

/// Typed operation performed by a node agent job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Create and start a new Backplane-managed Hermes container.
    CreateInstance,
    /// Start an existing Backplane-managed container.
    StartInstance,
    /// Stop an existing Backplane-managed container.
    StopInstance,
    /// Restart an existing Backplane-managed container.
    RestartInstance,
    /// Remove an existing Backplane-managed container (and optionally its data directory).
    DeleteInstance,
    /// Create a ZIP archive of an instance's data directory, then remove its container (and optionally its data directory).
    ArchiveInstance,
    /// Create a ZIP archive of an instance's data directory while keeping the container running.
    ExportInstance,
    /// Recreate a managed container with a new target image (and current spec resources) with
    /// readiness verification and rollback on failure.
    UpdateInstance,
    /// Apply updated CPU, memory, and PID resource limits live to a managed container.
    UpdateResources,
}

impl JobKind {
    /// Returns the canonical snake_case wire and storage representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CreateInstance => "create_instance",
            Self::StartInstance => "start_instance",
            Self::StopInstance => "stop_instance",
            Self::RestartInstance => "restart_instance",
            Self::DeleteInstance => "delete_instance",
            Self::ArchiveInstance => "archive_instance",
            Self::ExportInstance => "export_instance",
            Self::UpdateInstance => "update_instance",
            Self::UpdateResources => "update_resources",
        }
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobKind {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "create_instance" => Ok(Self::CreateInstance),
            "start_instance" => Ok(Self::StartInstance),
            "stop_instance" => Ok(Self::StopInstance),
            "restart_instance" => Ok(Self::RestartInstance),
            "delete_instance" => Ok(Self::DeleteInstance),
            "archive_instance" => Ok(Self::ArchiveInstance),
            "export_instance" => Ok(Self::ExportInstance),
            "update_instance" => Ok(Self::UpdateInstance),
            "update_resources" => Ok(Self::UpdateResources),
            _ => Err(DomainError::InvalidJobKind {
                value: s.to_owned(),
            }),
        }
    }
}

/// Lifecycle action requested via `POST /api/v1/instances/{id}/actions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstanceAction {
    /// Start a managed instance.
    Start,
    /// Stop a managed instance.
    Stop,
    /// Restart a managed instance.
    Restart,
    /// Delete a managed instance container.
    Delete,
}

impl InstanceAction {
    /// Returns the canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Delete => "delete",
        }
    }

    /// Maps the requested action to its corresponding [`JobKind`].
    #[must_use]
    pub const fn into_job_kind(self) -> JobKind {
        match self {
            Self::Start => JobKind::StartInstance,
            Self::Stop => JobKind::StopInstance,
            Self::Restart => JobKind::RestartInstance,
            Self::Delete => JobKind::DeleteInstance,
        }
    }
}

impl fmt::Display for InstanceAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for InstanceAction {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "start" => Ok(Self::Start),
            "stop" => Ok(Self::Stop),
            "restart" => Ok(Self::Restart),
            "delete" => Ok(Self::Delete),
            _ => Err(DomainError::InvalidInstanceAction {
                value: s.to_owned(),
            }),
        }
    }
}

/// Request body for `POST /api/v1/instances/{id}/actions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InstanceActionRequest {
    /// Lifecycle action to perform on the managed instance.
    pub action: InstanceAction,
}

/// Response body returned by `POST /api/v1/instances/{id}/actions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct InstanceActionResponse {
    /// Enqueued (or idempotently replayed) lifecycle job.
    pub job: JobSummary,
}

/// Operation mode requested via `POST /api/v1/instances/{id}/remove`.
///
/// Archives and exports package all regular files inside the instance's persistent data directory,
/// which may contain secrets, API keys, or credentials. Treat exported ZIP artifacts as sensitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemoveMode {
    /// Remove the managed container (and optionally its data directory when `delete_data` is true).
    Delete,
    /// Package the instance's data directory into a ZIP archive, remove the container, and mark
    /// the instance deleted (optionally removing the data directory when `delete_data` is true).
    Archive,
    /// Package the instance's data directory into a ZIP archive while leaving the container running
    /// and instance state unchanged.
    Export,
}

impl RemoveMode {
    /// Returns the canonical snake_case wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Archive => "archive",
            Self::Export => "export",
        }
    }

    /// Maps the removal mode to its corresponding [`JobKind`].
    #[must_use]
    pub const fn into_job_kind(self) -> JobKind {
        match self {
            Self::Delete => JobKind::DeleteInstance,
            Self::Archive => JobKind::ArchiveInstance,
            Self::Export => JobKind::ExportInstance,
        }
    }
}

impl fmt::Display for RemoveMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RemoveMode {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "delete" => Ok(Self::Delete),
            "archive" => Ok(Self::Archive),
            "export" => Ok(Self::Export),
            _ => Err(DomainError::InvalidRemoveMode {
                value: s.to_owned(),
            }),
        }
    }
}

/// Request body for `POST /api/v1/instances/{id}/remove`.
///
/// Note: `archive` and `export` ZIP artifacts contain all regular files from the instance data
/// directory (including any secrets or credentials stored there).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RemoveInstanceRequest {
    /// Removal or backup operation mode (`delete`, `archive`, or `export`).
    pub mode: RemoveMode,
    /// When `true` (for `delete` or `archive`), delete the instance's persistent host data
    /// directory after container removal (and after ZIP creation in `archive` mode).
    /// Ignored in `export` mode.
    #[serde(default)]
    pub delete_data: bool,
}

/// Response body returned by `POST /api/v1/instances/{id}/remove`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct RemoveInstanceResponse {
    /// Enqueued (or idempotently replayed) removal, archive, or export job.
    pub job: JobSummary,
}

/// Request body for `POST /api/v1/instances/{id}/update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateInstanceRequest {
    /// Target container image reference (tag and/or digest) to deploy.
    pub image: String,
}

/// Response body returned by `POST /api/v1/instances/{id}/update`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateInstanceResponse {
    /// Enqueued (or idempotently replayed) `update_instance` job.
    pub job: JobSummary,
}

/// Request body for `PATCH /api/v1/instances/{id}/resources`.
///
/// Omitted fields preserve their existing stored values. Persisted resource limits take effect on
/// the next container recreate (such as an instance update). `disk_bytes` is advisory metadata
/// only and is not enforced by rootless Podman.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateInstanceResourcesRequest {
    /// Optional updated container memory limit in bytes (strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional updated container CPU quota in fractional cores (finite and strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional updated `/dev/shm` size limit in bytes (strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional updated container PID limit (`PidsLimit`; strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
    /// Optional updated advisory disk budget in bytes (metadata only; strictly positive when set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
}

impl UpdateInstanceResourcesRequest {
    /// Returns `true` when no resource field was supplied in the patch request.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.memory_bytes.is_none()
            && self.cpus.is_none()
            && self.shm_bytes.is_none()
            && self.pids_limit.is_none()
            && self.disk_bytes.is_none()
    }
}

/// Response body returned by `PATCH /api/v1/instances/{id}/resources`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateInstanceResourcesResponse {
    /// Updated managed instance summary reflecting the incremented spec revision.
    pub instance: InstanceSummary,
    /// Effective persisted resource limits in the updated spec revision.
    pub resources: InstanceResources,
    /// Always `true`: updated container resource limits are applied on the next recreate/update.
    pub applies_on_next_recreate: bool,
}

/// Response body returned by `POST /api/v1/instances/{id}/resources/apply`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ApplyInstanceResourcesResponse {
    /// Enqueued (or idempotently replayed) `update_resources` job.
    pub job: JobSummary,
}

/// One-time Hermes webapp credentials returned only when newly generated during instance creation.
///
/// The password is never persisted in job results, specs, or logs, and is omitted on idempotent
/// replays or when webapp provisioning is disabled.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WebappCredentials {
    /// Provisioned Hermes webapp login username.
    pub username: String,
    /// Randomly generated one-time plaintext password.
    pub password: String,
    /// Optional public HTTP/HTTPS URL configured for the Hermes webapp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl fmt::Debug for WebappCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebappCredentials")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("url", &self.url)
            .finish()
    }
}

/// Webapp auto-provisioning parameters dispatched to the node agent inside [`CreateInstanceJobPayload`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WebappProvisioning {
    /// Hermes webapp login username to provision.
    pub username: String,
    /// Generated password supplied to `hermes webapp password --password-stdin` (never logged or returned in job results).
    pub password: String,
    /// Optional public HTTP/HTTPS URL configured via `hermes config set webapp.public_url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

impl fmt::Debug for WebappProvisioning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebappProvisioning")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("public_url", &self.public_url)
            .finish()
    }
}

/// Structured job result payload reported by the node agent upon completing an `archive_instance`
/// or `export_instance` job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ArchiveArtifactResult {
    /// Canonical filesystem path of the created ZIP artifact inside the configured archive root.
    pub archive_path: String,
    /// Safe download filename (`<instance-name>-<UTC timestamp>-<short uuid>.zip`).
    pub file_name: String,
    /// Exact size of the finalized ZIP archive in bytes.
    pub size_bytes: u64,
    /// Lowercase hexadecimal SHA-256 digest of the finalized ZIP archive.
    pub sha256: String,
    /// Operation mode that produced this archive (`archive` or `export`).
    pub mode: RemoveMode,
    /// Whether one or more unreadable files or directories were skipped during archive creation.
    #[serde(default)]
    pub partial: bool,
    /// Number of files or directories skipped due to permission errors during archive creation.
    #[serde(default)]
    pub skipped_unreadable: u64,
}

/// Response body returned by `POST /api/v1/instances`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateInstanceResponse {
    /// Newly registered managed instance summary.
    pub instance: InstanceSummary,
    /// Enqueued (or idempotently replayed) `create_instance` job.
    pub job: JobSummary,
    /// One-time Hermes webapp credentials returned only when newly generated on initial creation.
    /// Omitted on idempotent replays or when webapp provisioning is disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webapp: Option<WebappCredentials>,
}

/// Public representation of a lifecycle job returned by `GET /api/v1/jobs/{id}` and mutation routes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct JobSummary {
    /// Unique job identifier.
    pub id: String,
    /// Typed lifecycle operation kind.
    pub kind: JobKind,
    /// Target node UUID executing this job.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Target deterministic instance identifier, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<InstanceId>,
    /// Current durable job status.
    pub status: JobStatus,
    /// Per-node idempotency key associated with this job.
    pub idempotency_key: String,
    /// Number of times a node agent has claimed this job.
    pub attempts: u32,
    /// Human-readable error message when `status` is `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Structured result payload reported on completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub result: Option<serde_json::Value>,
    /// UTC timestamp when the job was created.
    pub created_at: DateTime<Utc>,
    /// UTC timestamp when the job was last claimed by a node agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    /// UTC timestamp when the job reached a terminal state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
}

/// Typed job dispatched to a node agent inside [`HeartbeatAck`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgentJob {
    /// Unique job identifier.
    pub id: String,
    /// Typed lifecycle operation kind.
    pub kind: JobKind,
    /// Target node UUID.
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Target deterministic instance identifier, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// Serialized JSON payload matching [`Self::kind`].
    pub payload_json: String,
}

/// Typed JSON payload serialized in [`AgentJob::payload_json`] for [`JobKind::CreateInstance`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CreateInstanceJobPayload {
    /// Deterministic instance identifier (`<node_id>:<name>`).
    pub instance_id: InstanceId,
    /// Spec revision number being provisioned.
    pub revision: u32,
    /// Validated declarative instance specification.
    pub spec: InstanceSpec,
    /// Optional Hermes webapp auto-provisioning parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webapp: Option<WebappProvisioning>,
}

/// Typed JSON payload serialized in [`AgentJob::payload_json`] for [`JobKind::UpdateResources`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateResourcesJobPayload {
    /// Deterministic instance identifier (`<node_id>:<name>`).
    pub instance_id: InstanceId,
    /// Container name on the hosting node.
    pub name: String,
    /// Host TCP port bound on `127.0.0.1` from the stored [`InstanceSpec`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_port: Option<u16>,
    /// Optional updated container memory limit in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    /// Optional updated container CPU quota in fractional cores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<f64>,
    /// Optional requested `/dev/shm` size limit change in bytes (live updates are unsupported by Podman and require recreate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_bytes: Option<u64>,
    /// Optional updated container PID limit (`PidsLimit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_limit: Option<i64>,
    /// Optional updated advisory disk budget in bytes (stored in spec only; not enforced by Podman).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
    /// Target spec revision committed on job success.
    #[serde(default)]
    pub target_revision: u32,
}

/// Typed JSON payload serialized in [`AgentJob::payload_json`] for [`JobKind::UpdateInstance`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct UpdateInstanceJobPayload {
    /// Deterministic instance identifier (`<node_id>:<name>`).
    pub instance_id: InstanceId,
    /// Previous validated declarative specification before the update.
    pub old_spec: InstanceSpec,
    /// Target validated declarative specification to deploy.
    pub new_spec: InstanceSpec,
    /// Target spec revision number committed on success.
    pub target_revision: u32,
}

/// Typed JSON payload serialized in [`AgentJob::payload_json`] for start/stop/restart/delete,
/// archive, and export jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InstanceActionJobPayload {
    /// Deterministic instance identifier (`<node_id>:<name>`).
    pub instance_id: InstanceId,
    /// Container name on the hosting node.
    pub name: String,
    /// Host TCP port bound on `127.0.0.1` from the stored [`InstanceSpec`], used for post-start
    /// readiness probing. Optional for backwards-compatible deserialization of legacy job payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_port: Option<u16>,
    /// Optional host data directory override from the stored [`InstanceSpec`], used by
    /// `delete_instance`, `archive_instance`, and `export_instance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
    /// Whether to delete the instance's persistent host data directory after container removal
    /// (used by `delete_instance` and `archive_instance`; defaults to `false` for legacy payloads).
    #[serde(default)]
    pub delete_data: bool,
}

/// Terminal execution status reported by a node agent in [`JobResultRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobResultStatus {
    /// Job completed successfully.
    Succeeded,
    /// Job failed with an error.
    Failed,
}

impl From<JobResultStatus> for JobStatus {
    fn from(value: JobResultStatus) -> Self {
        match value {
            JobResultStatus::Succeeded => Self::Succeeded,
            JobResultStatus::Failed => Self::Failed,
        }
    }
}

/// Request body posted by a node agent to `POST /api/v1/agents/jobs/{job_id}/result`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct JobResultRequest {
    /// Node UUID reporting the outcome (must match the job's target node).
    #[schema(value_type = String, format = Uuid)]
    pub node_id: NodeId,
    /// Terminal execution status (`succeeded` or `failed`).
    pub status: JobResultStatus,
    /// Optional structured execution output (for example container ID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub result: Option<serde_json::Value>,
    /// Human-readable error detail when `status` is `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Acknowledgement body returned by `POST /api/v1/agents/heartbeat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HeartbeatAck {
    /// Indicates the heartbeat was accepted.
    pub ok: bool,
    /// Zero or more claimed jobs assigned to this node for sequential execution.
    #[serde(default)]
    pub jobs: Vec<AgentJob>,
}

impl HeartbeatAck {
    /// Constructs a successful [`HeartbeatAck`] with the given claimed jobs.
    #[must_use]
    pub const fn ok(jobs: Vec<AgentJob>) -> Self {
        Self { ok: true, jobs }
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn valid_input(node_id: NodeId) -> CreateInstanceRequest {
        CreateInstanceRequest {
            name: "hermes-pilot-1".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            host_port: 19120,
            profile: InstanceProfile::Headless,
            public_url: None,
            webapp_username: None,
            provision_webapp: true,
            data_dir: Some("hermes-pilot-1".to_owned()),
            memory_bytes: Some(2 * 1024 * 1024 * 1024),
            cpus: Some(1.5),
            shm_bytes: Some(64 * 1024 * 1024),
            pids_limit: Some(256),
            disk_bytes: None,
            env: BTreeMap::from([("HERMES_MODE".to_owned(), "desktop".to_owned())]),
        }
    }

    #[test]
    fn validates_instance_name_and_port_bounds() {
        assert!(validate_instance_name("a").is_ok());
        assert!(validate_instance_name("hermes-01").is_ok());
        assert!(validate_instance_name(&"a".repeat(31)).is_ok());

        for bad in [
            "",
            "-leading-hyphen",
            "UpperCase",
            "has_underscore",
            "has space",
            "has/slash",
            &"a".repeat(32),
        ] {
            assert!(
                validate_instance_name(bad).is_err(),
                "name {bad:?} must be rejected"
            );
        }

        assert!(validate_host_port(1024).is_ok());
        assert!(validate_host_port(65535).is_ok());
        assert!(validate_host_port(0).is_err());
        assert!(validate_host_port(80).is_err());
        assert!(validate_host_port(1023).is_err());
    }

    #[test]
    fn instance_spec_validates_fields_and_rejects_bad_values() {
        let node_id = Uuid::new_v4();
        let spec = InstanceSpec::from_input(valid_input(node_id)).expect("valid spec");
        assert_eq!(spec.name, "hermes-pilot-1");
        assert_eq!(
            spec.instance_id(),
            InstanceId::deterministic(node_id, "hermes-pilot-1")
        );

        let mut bad_image = valid_input(node_id);
        bad_image.image = "  ".to_owned();
        assert!(InstanceSpec::from_input(bad_image).is_err());

        let mut bad_dir = valid_input(node_id);
        bad_dir.data_dir = Some("../escape".to_owned());
        assert!(InstanceSpec::from_input(bad_dir).is_err());

        let mut bad_mem = valid_input(node_id);
        bad_mem.memory_bytes = Some(0);
        assert!(InstanceSpec::from_input(bad_mem).is_err());

        let mut bad_cpus = valid_input(node_id);
        bad_cpus.cpus = Some(f64::NAN);
        assert!(InstanceSpec::from_input(bad_cpus).is_err());

        let mut bad_pids = valid_input(node_id);
        bad_pids.pids_limit = Some(0);
        assert!(InstanceSpec::from_input(bad_pids).is_err());

        let mut neg_pids = valid_input(node_id);
        neg_pids.pids_limit = Some(-10);
        assert!(InstanceSpec::from_input(neg_pids).is_err());

        let mut bad_disk = valid_input(node_id);
        bad_disk.disk_bytes = Some(0);
        assert!(InstanceSpec::from_input(bad_disk).is_err());

        let mut bad_env = valid_input(node_id);
        bad_env.env.insert("BAD=KEY".to_owned(), "v".to_owned());
        assert!(InstanceSpec::from_input(bad_env).is_err());
    }

    #[test]
    fn profile_defaults_apply_only_when_resource_fields_omitted() {
        let node_id = Uuid::new_v4();

        let desktop_minimal = CreateInstanceRequest {
            name: "hermes-desk".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
            host_port: 19121,
            profile: InstanceProfile::Desktop,
            public_url: None,
            webapp_username: None,
            provision_webapp: true,
            data_dir: None,
            memory_bytes: None,
            cpus: None,
            shm_bytes: None,
            pids_limit: None,
            disk_bytes: None,
            env: BTreeMap::new(),
        };
        let desk_spec = InstanceSpec::from_input(desktop_minimal).expect("desktop spec");
        let desk_defaults = InstanceProfile::Desktop.suggested_resources();
        assert_eq!(desk_spec.profile, InstanceProfile::Desktop);
        assert_eq!(desk_spec.memory_bytes, Some(desk_defaults.memory_bytes));
        assert_eq!(desk_spec.cpus, Some(desk_defaults.cpus));
        assert_eq!(desk_spec.shm_bytes, Some(desk_defaults.shm_bytes));
        assert_eq!(desk_spec.pids_limit, Some(desk_defaults.pids_limit));
        assert_eq!(desk_spec.disk_bytes, None);

        // Explicit values remain authoritative even when smaller than profile suggestions.
        let desktop_explicit = CreateInstanceRequest {
            name: "hermes-desk-custom".to_owned(),
            node_id,
            image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
            host_port: 19122,
            profile: InstanceProfile::Desktop,
            public_url: Some("https://desk.example.com".to_owned()),
            webapp_username: Some("alice".to_owned()),
            provision_webapp: true,
            data_dir: None,
            memory_bytes: Some(512 * 1024 * 1024),
            cpus: Some(0.5),
            shm_bytes: Some(128 * 1024 * 1024),
            pids_limit: Some(128),
            disk_bytes: Some(20 * 1024 * 1024 * 1024),
            env: BTreeMap::new(),
        };
        let custom_spec = InstanceSpec::from_input(desktop_explicit).expect("custom desktop spec");
        assert_eq!(custom_spec.memory_bytes, Some(512 * 1024 * 1024));
        assert_eq!(custom_spec.cpus, Some(0.5));
        assert_eq!(custom_spec.shm_bytes, Some(128 * 1024 * 1024));
        assert_eq!(custom_spec.pids_limit, Some(128));
        assert_eq!(custom_spec.disk_bytes, Some(20 * 1024 * 1024 * 1024));
        assert_eq!(
            custom_spec.public_url.as_deref(),
            Some("https://desk.example.com")
        );

        // Omitted profile in CreateInstanceRequest defaults to Desktop; explicit profile still wins.
        let create_omitted_json = format!(
            r#"{{"name":"hermes-new","node_id":"{node_id}","image":"hermes:1","host_port":19120}}"#
        );
        let decoded: CreateInstanceRequest =
            serde_json::from_str(&create_omitted_json).expect("deserialize create req");
        assert_eq!(decoded.profile, InstanceProfile::Desktop);
        assert!(decoded.provision_webapp);
        assert_eq!(decoded.public_url, None);
        assert_eq!(decoded.webapp_username, None);
        assert_eq!(decoded.pids_limit, None);
        assert_eq!(decoded.disk_bytes, None);

        let create_headless_json = format!(
            r#"{{"name":"hermes-hl","node_id":"{node_id}","image":"hermes:1","host_port":19120,"profile":"headless"}}"#
        );
        let decoded_hl: CreateInstanceRequest =
            serde_json::from_str(&create_headless_json).expect("deserialize headless create req");
        assert_eq!(decoded_hl.profile, InstanceProfile::Headless);

        // Legacy InstanceSpec JSON without profile still deserializes to Headless (enum #[default]).
        let legacy_spec_json = format!(
            r#"{{"name":"hermes-old","node_id":"{node_id}","image":"hermes:1","host_port":19120}}"#
        );
        let legacy_spec: InstanceSpec =
            serde_json::from_str(&legacy_spec_json).expect("deserialize legacy InstanceSpec");
        assert_eq!(legacy_spec.profile, InstanceProfile::Headless);
        assert_eq!(legacy_spec.public_url, None);
        assert_eq!(InstanceProfile::default(), InstanceProfile::Headless);
    }

    #[test]
    fn validates_image_references_and_resource_patches() {
        assert_eq!(
            validate_image_reference("  ghcr.io/hermes/hermes-desktop:v1.2.3  ")
                .expect("valid tagged image"),
            "ghcr.io/hermes/hermes-desktop:v1.2.3"
        );
        assert!(
            validate_image_reference(
                "ghcr.io/hermes/hermes-desktop@sha256:0123456789abcdef0123456789abcdef"
            )
            .is_ok()
        );
        for bad in [
            "",
            "   ",
            "has space:latest",
            "-leading-dash:1",
            "/leading-slash:1",
            "ghcr.io/hermes/app@",
            "ghcr.io/hermes/app@notadigest",
            "ghcr.io/hermes/app@sha256:zzzz",
        ] {
            assert!(
                validate_image_reference(bad).is_err(),
                "image {bad:?} must be rejected"
            );
        }

        let node_id = Uuid::new_v4();
        let spec = InstanceSpec::from_input(valid_input(node_id)).expect("valid spec");
        assert!(
            spec.with_resources(&UpdateInstanceResourcesRequest::default())
                .is_err(),
            "empty resource patch must be rejected"
        );
        let patched = spec
            .with_resources(&UpdateInstanceResourcesRequest {
                memory_bytes: Some(3 * 1024 * 1024 * 1024),
                cpus: None,
                shm_bytes: None,
                pids_limit: Some(512),
                disk_bytes: Some(10 * 1024 * 1024 * 1024),
            })
            .expect("valid resource patch");
        assert_eq!(patched.memory_bytes, Some(3 * 1024 * 1024 * 1024));
        assert_eq!(patched.cpus, Some(1.5));
        assert_eq!(patched.pids_limit, Some(512));
        assert_eq!(patched.disk_bytes, Some(10 * 1024 * 1024 * 1024));
    }

    #[test]
    fn job_and_action_enums_roundtrip_snake_case() {
        for status in [
            JobStatus::Pending,
            JobStatus::Running,
            JobStatus::Succeeded,
            JobStatus::Failed,
        ] {
            let parsed: JobStatus = status.as_str().parse().expect("parse JobStatus");
            assert_eq!(parsed, status);
            assert_eq!(
                serde_json::to_string(&status).expect("serialize JobStatus"),
                format!("\"{}\"", status.as_str())
            );
        }

        for kind in [
            JobKind::CreateInstance,
            JobKind::StartInstance,
            JobKind::StopInstance,
            JobKind::RestartInstance,
            JobKind::DeleteInstance,
            JobKind::ArchiveInstance,
            JobKind::ExportInstance,
            JobKind::UpdateInstance,
            JobKind::UpdateResources,
        ] {
            let parsed: JobKind = kind.as_str().parse().expect("parse JobKind");
            assert_eq!(parsed, kind);
            assert_eq!(
                serde_json::to_string(&kind).expect("serialize JobKind"),
                format!("\"{}\"", kind.as_str())
            );
        }

        for profile in [InstanceProfile::Headless, InstanceProfile::Desktop] {
            let parsed: InstanceProfile = profile.as_str().parse().expect("parse InstanceProfile");
            assert_eq!(parsed, profile);
            assert_eq!(
                serde_json::to_string(&profile).expect("serialize InstanceProfile"),
                format!("\"{}\"", profile.as_str())
            );
        }
        assert!("bogus".parse::<InstanceProfile>().is_err());

        for (action, expected_kind) in [
            (InstanceAction::Start, JobKind::StartInstance),
            (InstanceAction::Stop, JobKind::StopInstance),
            (InstanceAction::Restart, JobKind::RestartInstance),
            (InstanceAction::Delete, JobKind::DeleteInstance),
        ] {
            assert_eq!(action.into_job_kind(), expected_kind);
            let parsed: InstanceAction = action.as_str().parse().expect("parse InstanceAction");
            assert_eq!(parsed, action);
        }

        for (mode, expected_kind) in [
            (RemoveMode::Delete, JobKind::DeleteInstance),
            (RemoveMode::Archive, JobKind::ArchiveInstance),
            (RemoveMode::Export, JobKind::ExportInstance),
        ] {
            assert_eq!(mode.into_job_kind(), expected_kind);
            let parsed: RemoveMode = mode.as_str().parse().expect("parse RemoveMode");
            assert_eq!(parsed, mode);
            assert_eq!(
                serde_json::to_string(&mode).expect("serialize RemoveMode"),
                format!("\"{}\"", mode.as_str())
            );
        }
    }

    #[test]
    fn remove_instance_request_defaults_delete_data_to_false() {
        let minimal: RemoveInstanceRequest =
            serde_json::from_str(r#"{"mode":"archive"}"#).expect("deserialize minimal remove req");
        assert_eq!(minimal.mode, RemoveMode::Archive);
        assert!(!minimal.delete_data);

        let with_delete: RemoveInstanceRequest =
            serde_json::from_str(r#"{"mode":"delete","delete_data":true}"#)
                .expect("deserialize remove req with delete_data");
        assert_eq!(with_delete.mode, RemoveMode::Delete);
        assert!(with_delete.delete_data);

        let export_req: RemoveInstanceRequest =
            serde_json::from_str(r#"{"mode":"export"}"#).expect("deserialize export req");
        assert_eq!(export_req.mode, RemoveMode::Export);
        assert!(!export_req.delete_data);
    }

    #[test]
    fn heartbeat_ack_defaults_empty_jobs_when_omitted() {
        let ack: HeartbeatAck =
            serde_json::from_str(r#"{"ok":true}"#).expect("deserialize legacy ok ack");
        assert!(ack.ok);
        assert!(ack.jobs.is_empty());
    }

    #[test]
    fn action_job_payload_deserializes_with_and_without_optional_fields() {
        let legacy: InstanceActionJobPayload = serde_json::from_str(
            r#"{"instance_id":"11111111-2222-3333-4444-555555555555:hermes-a","name":"hermes-a"}"#,
        )
        .expect("deserialize legacy action payload");
        assert_eq!(legacy.name, "hermes-a");
        assert_eq!(legacy.host_port, None);
        assert_eq!(legacy.data_dir, None);
        assert!(!legacy.delete_data);

        let extended = InstanceActionJobPayload {
            instance_id: InstanceId::new("11111111-2222-3333-4444-555555555555:hermes-a"),
            name: "hermes-a".to_owned(),
            host_port: Some(19125),
            data_dir: Some("custom/hermes-a".to_owned()),
            delete_data: true,
        };
        let encoded = serde_json::to_string(&extended).expect("serialize action payload");
        let decoded: InstanceActionJobPayload =
            serde_json::from_str(&encoded).expect("deserialize extended action payload");
        assert_eq!(decoded, extended);
        assert_eq!(HERMES_GATEWAY_CMD, &["gateway", "run"]);
    }

    #[test]
    fn archive_artifact_result_roundtrips_json() {
        let artifact = ArchiveArtifactResult {
            archive_path:
                "/home/somhairle/backplane/data/archives/hermes-a-20261229T120000Z-12345678.zip"
                    .to_owned(),
            file_name: "hermes-a-20261229T120000Z-12345678.zip".to_owned(),
            size_bytes: 4096,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
            mode: RemoveMode::Archive,
            partial: true,
            skipped_unreadable: 2,
        };
        let encoded = serde_json::to_string(&artifact).expect("serialize archive artifact");
        let decoded: ArchiveArtifactResult =
            serde_json::from_str(&encoded).expect("deserialize archive artifact");
        assert_eq!(decoded, artifact);

        // Legacy archive result JSON without partial/skipped_unreadable defaults cleanly.
        let legacy: ArchiveArtifactResult = serde_json::from_str(
            r#"{"archive_path":"/tmp/a.zip","file_name":"a.zip","size_bytes":10,"sha256":"abcd","mode":"export"}"#,
        )
        .expect("deserialize legacy archive artifact");
        assert!(!legacy.partial);
        assert_eq!(legacy.skipped_unreadable, 0);
    }

    #[test]
    fn validates_public_url_and_webapp_username_and_redacts_secrets_in_debug() {
        assert_eq!(
            validate_public_url("  HTTPS://hermes.example.com/app  ").expect("valid https url"),
            "https://hermes.example.com/app"
        );
        assert_eq!(
            validate_public_url("http://127.0.0.1:9120").expect("valid http url"),
            "http://127.0.0.1:9120"
        );
        for bad_url in [
            "",
            "   ",
            "ftp://example.com",
            "https://",
            "https://user:pass@example.com",
            "https://has space.example.com",
            "not-a-url",
        ] {
            assert!(
                validate_public_url(bad_url).is_err(),
                "url {bad_url:?} must be rejected"
            );
        }

        assert_eq!(
            validate_webapp_username("  alice  ").expect("valid username"),
            "alice"
        );
        for bad_user in ["", "   ", "bad user", "alice:bob", "bad\nuser"] {
            assert!(
                validate_webapp_username(bad_user).is_err(),
                "username {bad_user:?} must be rejected"
            );
        }

        let creds = WebappCredentials {
            username: "alice".to_owned(),
            password: "super-secret-password".to_owned(),
            url: Some("https://alice.example.com".to_owned()),
        };
        let creds_dbg = format!("{creds:?}");
        assert!(!creds_dbg.contains("super-secret-password"));
        assert!(creds_dbg.contains("[REDACTED]"));

        let prov = WebappProvisioning {
            username: "alice".to_owned(),
            password: "another-secret-password".to_owned(),
            public_url: Some("https://alice.example.com".to_owned()),
        };
        let prov_dbg = format!("{prov:?}");
        assert!(!prov_dbg.contains("another-secret-password"));
        assert!(prov_dbg.contains("[REDACTED]"));

        let update_res_payload = UpdateResourcesJobPayload {
            instance_id: InstanceId::new("11111111-2222-3333-4444-555555555555:hermes-a"),
            name: "hermes-a".to_owned(),
            host_port: Some(19125),
            memory_bytes: Some(4 * 1024 * 1024 * 1024),
            cpus: Some(2.0),
            shm_bytes: None,
            pids_limit: Some(512),
            disk_bytes: None,
            target_revision: 3,
        };
        let enc = serde_json::to_string(&update_res_payload).expect("serialize update resources");
        let dec: UpdateResourcesJobPayload =
            serde_json::from_str(&enc).expect("deserialize update resources");
        assert_eq!(dec, update_res_payload);
    }
}
