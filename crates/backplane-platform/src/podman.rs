//! Podman REST API client speaking HTTP/1.1 over a Unix domain socket.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use backplane_domain::{
    HERMES_GATEWAY_PORT, HealthStatus, LABEL_VERSION, PortMapping, RuntimeKind,
};
use serde::{Deserialize, Serialize};

use crate::ContainerRuntime;
use crate::error::PlatformError;
use crate::types::{
    CreateContainerSpec, RuntimeCapabilities, RuntimeContainer, RuntimeEndpoint, RuntimeVersion,
    validate_container_command, validate_create_container_spec, verify_managed_labels,
};

const PODMAN_VERSION_PATH: &str = "/v4.0.0/libpod/version";
const PODMAN_CONTAINERS_PATH: &str = "/v4.0.0/libpod/containers/json?all=true";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ERROR_BODY_LEN: usize = 256;
const MAX_CPUS: f64 = 1024.0;
const NANOS_PER_CPU: f64 = 1_000_000_000.0;

/// Podman container runtime client communicating over a [`RuntimeEndpoint`].
#[derive(Debug, Clone)]
pub struct PodmanRuntime {
    kind: RuntimeKind,
    endpoint: RuntimeEndpoint,
    timeout: Duration,
}

impl PodmanRuntime {
    /// Creates a new [`PodmanRuntime`] bound to the given endpoint and runtime kind.
    #[must_use]
    pub fn new(endpoint: RuntimeEndpoint, kind: RuntimeKind) -> Self {
        Self {
            kind,
            endpoint,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Overrides the per-request I/O timeout.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    async fn request_bytes(
        &self,
        method: hyper::Method,
        uri_path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
        match &self.endpoint {
            RuntimeEndpoint::UnixSocket(socket_path) => {
                let fut = unix_http_request(socket_path, method, uri_path, body);
                tokio::time::timeout(self.timeout, fut).await.map_err(|_| {
                    PlatformError::Transport {
                        message: format!(
                            "podman request to {uri_path} timed out after {:?}",
                            self.timeout
                        ),
                    }
                })?
            }
            RuntimeEndpoint::NamedPipe(_)
            | RuntimeEndpoint::TcpTls { .. }
            | RuntimeEndpoint::Ssh { .. } => Err(PlatformError::UnsupportedOperation {
                operation: "podman_http_transport".to_owned(),
                reason: "only Unix socket Podman transport is currently implemented".to_owned(),
            }),
        }
    }

    async fn inspect_and_verify_managed(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<RuntimeContainer, PlatformError> {
        let inspected = self.inspect_container(name_or_id).await?;
        verify_managed_labels(&inspected, expected_instance_id)?;
        Ok(inspected)
    }
}

#[async_trait::async_trait]
impl ContainerRuntime for PodmanRuntime {
    fn kind(&self) -> RuntimeKind {
        self.kind
    }

    fn endpoint(&self) -> Option<&RuntimeEndpoint> {
        Some(&self.endpoint)
    }

    fn capabilities(&self) -> RuntimeCapabilities {
        RuntimeCapabilities::podman_lifecycle()
    }

    async fn version(&self) -> Result<RuntimeVersion, PlatformError> {
        let (status, body) = self
            .request_bytes(hyper::Method::GET, PODMAN_VERSION_PATH, None)
            .await?;
        if !status.is_success() {
            return Err(parse_podman_error(status, &body));
        }
        parse_version_response(&body)
    }

    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError> {
        let (status, body) = self
            .request_bytes(hyper::Method::GET, PODMAN_CONTAINERS_PATH, None)
            .await?;
        if !status.is_success() {
            return Err(parse_podman_error(status, &body));
        }
        parse_containers_response(&body)
    }

    async fn inspect_container(&self, id: &str) -> Result<RuntimeContainer, PlatformError> {
        let safe_id = validate_container_id(id)?;
        let path = format!("/v4.0.0/libpod/containers/{safe_id}/json");
        let (status, body) = self.request_bytes(hyper::Method::GET, &path, None).await?;
        if status == hyper::StatusCode::NOT_FOUND {
            return Err(PlatformError::NotFound {
                resource: safe_id.to_owned(),
            });
        }
        if !status.is_success() {
            return Err(parse_podman_error(status, &body));
        }
        parse_inspect_response(&body)
    }

    async fn create_container(&self, spec: &CreateContainerSpec) -> Result<String, PlatformError> {
        validate_create_container_spec(spec)?;
        let safe_name = validate_container_id(&spec.name)?;
        let payload = build_create_container_body(spec)?;
        let path = format!("/v4.0.0/containers/create?name={safe_name}");
        let (status, body) = self
            .request_bytes(hyper::Method::POST, &path, Some(payload))
            .await?;
        if !status.is_success() {
            return Err(parse_podman_error(status, &body));
        }
        parse_create_response(&body)
    }

    async fn start_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        if inspected.state.eq_ignore_ascii_case("running") {
            return Ok(());
        }
        let target_id = validate_container_id(&inspected.id)?;
        let path = format!("/v4.0.0/containers/{target_id}/start");
        let (status, body) = self.request_bytes(hyper::Method::POST, &path, None).await?;
        if status.is_success() || status == hyper::StatusCode::NOT_MODIFIED {
            return Ok(());
        }
        Err(parse_podman_error(status, &body))
    }

    async fn stop_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        if matches!(
            inspected.state.to_ascii_lowercase().as_str(),
            "exited" | "stopped" | "created"
        ) {
            return Ok(());
        }
        let target_id = validate_container_id(&inspected.id)?;
        let path = format!("/v4.0.0/containers/{target_id}/stop");
        let (status, body) = self.request_bytes(hyper::Method::POST, &path, None).await?;
        if status.is_success() || status == hyper::StatusCode::NOT_MODIFIED {
            return Ok(());
        }
        Err(parse_podman_error(status, &body))
    }

    async fn restart_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<(), PlatformError> {
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        let target_id = validate_container_id(&inspected.id)?;
        let path = format!("/v4.0.0/containers/{target_id}/restart");
        let (status, body) = self.request_bytes(hyper::Method::POST, &path, None).await?;
        if status.is_success() {
            return Ok(());
        }
        Err(parse_podman_error(status, &body))
    }

    async fn remove_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        force: bool,
    ) -> Result<(), PlatformError> {
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        let target_id = validate_container_id(&inspected.id)?;
        let path = format!("/v4.0.0/containers/{target_id}?force={force}");
        let (status, body) = self
            .request_bytes(hyper::Method::DELETE, &path, None)
            .await?;
        if status.is_success() {
            return Ok(());
        }
        Err(parse_podman_error(status, &body))
    }

    async fn rename_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        new_name: &str,
    ) -> Result<(), PlatformError> {
        let safe_new_name =
            validate_container_id(new_name).map_err(|err| PlatformError::InvalidSpec {
                reason: err.to_string(),
            })?;
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        let target_id = validate_container_id(&inspected.id)?;
        let path = format!("/v4.0.0/containers/{target_id}/rename?name={safe_new_name}");
        let (status, body) = self.request_bytes(hyper::Method::POST, &path, None).await?;
        if status.is_success() {
            return Ok(());
        }
        Err(parse_podman_error(status, &body))
    }
}

fn validate_container_id(id: &str) -> Result<&str, PlatformError> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(PlatformError::InvalidResponse {
            message: format!("invalid container identifier: {id:?}"),
        });
    }
    Ok(trimmed)
}

#[cfg(unix)]
async fn unix_http_request(
    socket_path: &Path,
    method: hyper::Method,
    uri_path: &str,
    body: Option<Vec<u8>>,
) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
    use http_body_util::{BodyExt, Full};
    use hyper::Request;
    use hyper::body::Bytes;
    use hyper::client::conn::http1;
    use hyper_util::rt::TokioIo;
    use tokio::net::UnixStream;

    let stream = UnixStream::connect(socket_path).await.map_err(|err| {
        PlatformError::RuntimeUnavailable {
            endpoint: socket_path.display().to_string(),
            reason: err.to_string(),
        }
    })?;

    let io = TokioIo::new(stream);
    let (mut sender, conn) =
        http1::handshake(io)
            .await
            .map_err(|err| PlatformError::Transport {
                message: format!("podman HTTP/1.1 handshake failed: {err}"),
            })?;

    tokio::spawn(async move {
        if let Err(err) = conn.await {
            tracing::debug!(error = %err, "podman unix socket connection closed");
        }
    });

    let mut builder = Request::builder()
        .method(method.clone())
        .uri(uri_path)
        .header(hyper::header::HOST, "d")
        .header(hyper::header::ACCEPT, "application/json");

    let payload = match body {
        Some(bytes) => {
            builder = builder
                .header(hyper::header::CONTENT_TYPE, "application/json")
                .header(hyper::header::CONTENT_LENGTH, bytes.len());
            Full::new(Bytes::from(bytes))
        }
        None => {
            if method == hyper::Method::POST {
                builder = builder.header(hyper::header::CONTENT_LENGTH, 0);
            }
            Full::new(Bytes::new())
        }
    };

    let request = builder
        .body(payload)
        .map_err(|err| PlatformError::Transport {
            message: format!("failed to build podman request: {err}"),
        })?;

    let response = sender
        .send_request(request)
        .await
        .map_err(|err| PlatformError::Transport {
            message: format!("podman {method} {uri_path} failed: {err}"),
        })?;

    let status = response.status();
    let collected =
        response
            .into_body()
            .collect()
            .await
            .map_err(|err| PlatformError::Transport {
                message: format!("failed reading podman response body: {err}"),
            })?;

    Ok((status, collected.to_bytes().to_vec()))
}

#[cfg(not(unix))]
async fn unix_http_request(
    _socket_path: &Path,
    _method: hyper::Method,
    _uri_path: &str,
    _body: Option<Vec<u8>>,
) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
    Err(PlatformError::UnsupportedOperation {
        operation: "unix_socket_http".to_owned(),
        reason: "Unix domain sockets are not supported on this operating system".to_owned(),
    })
}

#[derive(Debug, Serialize)]
struct CompatPortBinding {
    #[serde(rename = "HostIp")]
    host_ip: String,
    #[serde(rename = "HostPort")]
    host_port: String,
}

#[derive(Debug, Serialize)]
struct CompatRestartPolicy {
    #[serde(rename = "Name")]
    name: String,
}

#[derive(Debug, Serialize)]
struct CompatHostConfig {
    #[serde(rename = "Binds")]
    binds: Vec<String>,
    #[serde(rename = "PortBindings")]
    port_bindings: BTreeMap<String, Vec<CompatPortBinding>>,
    #[serde(rename = "RestartPolicy")]
    restart_policy: CompatRestartPolicy,
    #[serde(rename = "Memory", skip_serializing_if = "Option::is_none")]
    memory: Option<u64>,
    #[serde(rename = "NanoCpus", skip_serializing_if = "Option::is_none")]
    nano_cpus: Option<u64>,
    #[serde(rename = "ShmSize", skip_serializing_if = "Option::is_none")]
    shm_size: Option<u64>,
    #[serde(rename = "PidsLimit", skip_serializing_if = "Option::is_none")]
    pids_limit: Option<i64>,
}

#[derive(Debug, Serialize)]
struct CompatCreateContainerRequest {
    #[serde(rename = "Image")]
    image: String,
    #[serde(rename = "Cmd")]
    cmd: Vec<String>,
    #[serde(rename = "Env")]
    env: Vec<String>,
    #[serde(rename = "ExposedPorts")]
    exposed_ports: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(rename = "Labels")]
    labels: BTreeMap<String, String>,
    #[serde(rename = "HostConfig")]
    host_config: CompatHostConfig,
}

#[derive(Debug, Deserialize)]
struct RawCreateResponse {
    #[serde(rename = "Id", alias = "id", default)]
    id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawPodmanError {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    cause: Option<String>,
}

fn cpus_to_nano_cpus(cpus: Option<f64>) -> Result<Option<u64>, PlatformError> {
    let Some(cores) = cpus else {
        return Ok(None);
    };
    if !cores.is_finite() || cores <= 0.0 || cores > MAX_CPUS {
        return Err(PlatformError::InvalidSpec {
            reason: format!("cpus must be finite and in (0, {MAX_CPUS}], got {cores}"),
        });
    }
    let scaled = (cores * NANOS_PER_CPU).round();
    let nanos = scaled as u64;
    if nanos == 0 {
        return Err(PlatformError::InvalidSpec {
            reason: format!("cpus value {cores} rounds to 0 nano-CPUs"),
        });
    }
    Ok(Some(nanos))
}

/// Builds the Docker-compatible `/v4.0.0/containers/create` JSON body from [`CreateContainerSpec`].
///
/// Explicitly validates and serializes [`CreateContainerSpec::command`] into `"Cmd"` so the
/// transport never falls back to image defaults or hardcodes an application command.
pub(crate) fn build_create_container_body(
    spec: &CreateContainerSpec,
) -> Result<Vec<u8>, PlatformError> {
    validate_container_command(&spec.command)?;

    let port_key = format!("{HERMES_GATEWAY_PORT}/tcp");
    let env = spec
        .env
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>();
    let exposed_ports = BTreeMap::from([(port_key.clone(), BTreeMap::new())]);
    let port_bindings = BTreeMap::from([(
        port_key,
        vec![CompatPortBinding {
            host_ip: "127.0.0.1".to_owned(),
            host_port: spec.host_port.to_string(),
        }],
    )]);
    let binds = vec![format!("{}:/opt/data", spec.data_dir.display())];
    let nano_cpus = cpus_to_nano_cpus(spec.cpus)?;

    let body = CompatCreateContainerRequest {
        image: spec.image.clone(),
        cmd: spec.command.clone(),
        env,
        exposed_ports,
        labels: spec.labels.clone(),
        host_config: CompatHostConfig {
            binds,
            port_bindings,
            restart_policy: CompatRestartPolicy {
                name: "unless-stopped".to_owned(),
            },
            memory: spec.memory_bytes,
            nano_cpus,
            shm_size: spec.shm_bytes,
            pids_limit: spec.pids_limit,
        },
    };

    serde_json::to_vec(&body).map_err(|err| PlatformError::InvalidSpec {
        reason: format!("failed to serialize container create body: {err}"),
    })
}

fn parse_create_response(body: &[u8]) -> Result<String, PlatformError> {
    let raw: RawCreateResponse =
        serde_json::from_slice(body).map_err(|err| PlatformError::InvalidResponse {
            message: format!("failed to parse podman create response JSON: {err}"),
        })?;
    raw.id
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| PlatformError::InvalidResponse {
            message: "podman create response missing Id field".to_owned(),
        })
}

fn parse_podman_error(status: hyper::StatusCode, body: &[u8]) -> PlatformError {
    let parsed = serde_json::from_slice::<RawPodmanError>(body).ok();
    let structured_msg = parsed.and_then(|err| {
        let msg = err.message.filter(|s| !s.trim().is_empty());
        let cause = err.cause.filter(|s| !s.trim().is_empty());
        match (msg, cause) {
            (Some(m), Some(c)) if m != c => Some(format!("{m}: {c}")),
            (Some(m), _) => Some(m),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        }
    });

    let message = structured_msg.unwrap_or_else(|| {
        let text = String::from_utf8_lossy(body);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            status
                .canonical_reason()
                .unwrap_or("unexpected runtime error")
                .to_owned()
        } else {
            truncate_utf8(trimmed, MAX_ERROR_BODY_LEN)
        }
    });

    PlatformError::RuntimeApiError {
        status: status.as_u16(),
        message,
    }
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &input[..end])
}

#[derive(Debug, Deserialize)]
struct RawPodmanVersion {
    #[serde(rename = "Version", alias = "version", default)]
    version: Option<String>,
    #[serde(rename = "ApiVersion", alias = "api_version", default)]
    api_version: Option<String>,
    #[serde(rename = "OsArch", alias = "os_arch", default)]
    os_arch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawPodmanPort {
    #[serde(
        rename = "container_port",
        alias = "ContainerPort",
        alias = "PrivatePort"
    )]
    container_port: u16,
    #[serde(
        rename = "host_port",
        alias = "HostPort",
        alias = "PublicPort",
        default
    )]
    host_port: Option<u16>,
    #[serde(rename = "host_ip", alias = "HostIP", alias = "IP", default)]
    host_ip: Option<String>,
    #[serde(rename = "protocol", alias = "Protocol", alias = "Type", default)]
    protocol: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawPodmanContainer {
    #[serde(rename = "Id", alias = "id")]
    id: String,
    #[serde(rename = "Names", alias = "names", default)]
    names: Option<Vec<String>>,
    #[serde(rename = "Image", alias = "image", default)]
    image: Option<String>,
    #[serde(rename = "ImageDigest", alias = "image_digest", default)]
    image_digest: Option<String>,
    #[serde(rename = "ImageID", alias = "image_id", default)]
    image_id: Option<String>,
    #[serde(rename = "ImageCreated", alias = "image_created", default)]
    image_created: Option<String>,
    #[serde(rename = "State", alias = "state", default)]
    state: Option<String>,
    #[serde(rename = "Status", alias = "status", default)]
    status: Option<String>,
    #[serde(rename = "Health", alias = "health", default)]
    health: Option<String>,
    #[serde(rename = "Ports", alias = "ports", default)]
    ports: Option<Vec<RawPodmanPort>>,
    #[serde(rename = "Labels", alias = "labels", default)]
    labels: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct RawInspectHealth {
    #[serde(rename = "Status", alias = "status", default)]
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawInspectState {
    #[serde(rename = "Status", alias = "status", default)]
    status: Option<String>,
    #[serde(rename = "Health", alias = "health", default)]
    health: Option<RawInspectHealth>,
    #[serde(rename = "RestartCount", alias = "restart_count", default)]
    restart_count: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RawInspectConfig {
    #[serde(rename = "Image", alias = "image", default)]
    image: Option<String>,
    #[serde(rename = "Labels", alias = "labels", default)]
    labels: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct RawPodmanInspect {
    #[serde(rename = "Id", alias = "id")]
    id: String,
    #[serde(rename = "Name", alias = "name", default)]
    name: Option<String>,
    #[serde(rename = "ImageName", alias = "image_name", default)]
    image_name: Option<String>,
    #[serde(rename = "ImageDigest", alias = "image_digest", default)]
    image_digest: Option<String>,
    #[serde(rename = "Image", alias = "image_id", default)]
    image_id: Option<String>,
    #[serde(rename = "ImageCreated", alias = "image_created", default)]
    image_created: Option<String>,
    #[serde(rename = "RestartCount", alias = "restart_count", default)]
    restart_count: Option<u32>,
    #[serde(rename = "State", alias = "state", default)]
    state: Option<RawInspectState>,
    #[serde(rename = "Config", alias = "config", default)]
    config: Option<RawInspectConfig>,
}

/// Parses a Podman `/libpod/version` JSON payload.
pub(crate) fn parse_version_response(body: &[u8]) -> Result<RuntimeVersion, PlatformError> {
    let raw: RawPodmanVersion =
        serde_json::from_slice(body).map_err(|err| PlatformError::InvalidResponse {
            message: format!("failed to parse podman version JSON: {err}"),
        })?;
    let version = raw
        .version
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| PlatformError::InvalidResponse {
            message: "podman version response missing Version field".to_owned(),
        })?;
    Ok(RuntimeVersion {
        version,
        api_version: raw.api_version,
        os_arch: raw.os_arch,
    })
}

/// Parses a Podman `/libpod/containers/json?all=true` JSON payload.
pub(crate) fn parse_containers_response(
    body: &[u8],
) -> Result<Vec<RuntimeContainer>, PlatformError> {
    let raw_list: Vec<RawPodmanContainer> =
        serde_json::from_slice(body).map_err(|err| PlatformError::InvalidResponse {
            message: format!("failed to parse podman containers JSON: {err}"),
        })?;

    let containers = raw_list
        .into_iter()
        .map(|raw| {
            let name = raw
                .names
                .unwrap_or_default()
                .into_iter()
                .find(|entry| !entry.trim().is_empty())
                .map(|entry| entry.trim().trim_start_matches('/').to_owned())
                .unwrap_or_else(|| raw.id.clone());

            let health = parse_health(raw.health.as_deref(), raw.status.as_deref());
            let ports = raw
                .ports
                .unwrap_or_default()
                .into_iter()
                .map(|port| PortMapping {
                    container_port: port.container_port,
                    host_port: port.host_port.filter(|p| *p > 0),
                    host_ip: port.host_ip.filter(|ip| !ip.trim().is_empty()),
                    protocol: port.protocol.unwrap_or_else(|| "tcp".to_owned()),
                })
                .collect();

            let labels = raw.labels.unwrap_or_default();
            let version = extract_version_from_labels(&labels);
            let image_digest = normalize_image_digest(raw.image_digest, raw.image_id);
            let image_created_at = extract_image_created(raw.image_created, &labels);

            RuntimeContainer {
                id: raw.id,
                name,
                image: raw.image.unwrap_or_default(),
                state: raw.state.unwrap_or_else(|| "unknown".to_owned()),
                status_text: raw.status.filter(|s| !s.trim().is_empty()),
                health,
                ports,
                labels,
                restart_count: None,
                version,
                image_digest,
                image_created_at,
            }
        })
        .collect();

    Ok(containers)
}

pub(crate) fn parse_inspect_response(body: &[u8]) -> Result<RuntimeContainer, PlatformError> {
    let raw: RawPodmanInspect =
        serde_json::from_slice(body).map_err(|err| PlatformError::InvalidResponse {
            message: format!("failed to parse podman inspect JSON: {err}"),
        })?;

    let name = raw
        .name
        .filter(|n| !n.trim().is_empty())
        .map(|n| n.trim().trim_start_matches('/').to_owned())
        .unwrap_or_else(|| raw.id.clone());

    let (state_str, health_str, state_restart_count) = match raw.state {
        Some(state) => (
            state.status.unwrap_or_else(|| "unknown".to_owned()),
            state.health.and_then(|h| h.status),
            state.restart_count,
        ),
        None => ("unknown".to_owned(), None, None),
    };

    let (config_image, labels) = match raw.config {
        Some(cfg) => (cfg.image, cfg.labels.unwrap_or_default()),
        None => (None, BTreeMap::new()),
    };

    let image = raw.image_name.or(config_image).unwrap_or_default();
    let health = parse_health(health_str.as_deref(), None);
    let restart_count = raw.restart_count.or(state_restart_count);
    let version = extract_version_from_labels(&labels);
    let image_digest = normalize_image_digest(raw.image_digest, raw.image_id);
    let image_created_at = extract_image_created(raw.image_created, &labels);

    Ok(RuntimeContainer {
        id: raw.id,
        name,
        image,
        state: state_str,
        status_text: None,
        health,
        ports: Vec::new(),
        labels,
        restart_count,
        version,
        image_digest,
        image_created_at,
    })
}

fn extract_version_from_labels(labels: &BTreeMap<String, String>) -> Option<String> {
    for key in [
        LABEL_VERSION,
        "hermes.version",
        "org.opencontainers.image.version",
    ] {
        if let Some(value) = labels.get(key).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            return Some(value.to_owned());
        }
    }
    None
}

fn extract_image_created(
    explicit: Option<String>,
    labels: &BTreeMap<String, String>,
) -> Option<String> {
    explicit
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            labels
                .get("org.opencontainers.image.created")
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        })
}

fn normalize_image_digest(
    explicit_digest: Option<String>,
    image_id: Option<String>,
) -> Option<String> {
    if let Some(digest) = explicit_digest
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        return Some(digest);
    }
    let id = image_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())?;
    if id.starts_with("sha256:") || id.contains(':') {
        return Some(id);
    }
    if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(format!("sha256:{id}"));
    }
    Some(id)
}

fn parse_health(explicit: Option<&str>, status_text: Option<&str>) -> Option<HealthStatus> {
    if let Some(raw) = explicit {
        match raw.trim().to_ascii_lowercase().as_str() {
            "healthy" => return Some(HealthStatus::Healthy),
            "unhealthy" => return Some(HealthStatus::Unhealthy),
            "starting" | "none" | "" => {}
            _ => return Some(HealthStatus::Unknown),
        }
    }

    if let Some(status) = status_text {
        let lower = status.to_ascii_lowercase();
        if lower.contains("(unhealthy)") {
            return Some(HealthStatus::Unhealthy);
        }
        if lower.contains("(healthy)") {
            return Some(HealthStatus::Healthy);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use backplane_domain::{LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID};

    use super::*;

    fn sample_create_spec() -> CreateContainerSpec {
        CreateContainerSpec {
            name: "hermes-pilot".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            command: vec!["gateway".to_owned(), "run".to_owned()],
            labels: BTreeMap::from([
                (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                (
                    LABEL_INSTANCE_ID.to_owned(),
                    "11111111-2222-3333-4444-555555555555:hermes-pilot".to_owned(),
                ),
                (
                    LABEL_NODE_ID.to_owned(),
                    "11111111-2222-3333-4444-555555555555".to_owned(),
                ),
            ]),
            env: BTreeMap::from([("HERMES_ENV".to_owned(), "pilot".to_owned())]),
            host_port: 19125,
            data_dir: PathBuf::from("/var/lib/backplane/instances/hermes-pilot"),
            memory_bytes: Some(2 * 1024 * 1024 * 1024),
            cpus: Some(1.5),
            shm_bytes: Some(64 * 1024 * 1024),
            pids_limit: Some(512),
        }
    }

    #[test]
    fn builds_expected_docker_compat_create_payload() {
        let spec = sample_create_spec();
        let bytes = build_create_container_body(&spec).expect("build create body");
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");

        assert_eq!(parsed["Image"], "ghcr.io/hermes/hermes-desktop:latest");
        assert_eq!(parsed["Cmd"], serde_json::json!(["gateway", "run"]));
        assert_eq!(parsed["Env"], serde_json::json!(["HERMES_ENV=pilot"]));
        assert_eq!(parsed["ExposedPorts"]["9120/tcp"], serde_json::json!({}));
        assert_eq!(parsed["Labels"][LABEL_MANAGED], LABEL_MANAGED_TRUE);
        assert_eq!(
            parsed["HostConfig"]["Binds"],
            serde_json::json!(["/var/lib/backplane/instances/hermes-pilot:/opt/data"])
        );
        assert_eq!(
            parsed["HostConfig"]["PortBindings"]["9120/tcp"][0]["HostIp"],
            "127.0.0.1"
        );
        assert_eq!(
            parsed["HostConfig"]["PortBindings"]["9120/tcp"][0]["HostPort"],
            "19125"
        );
        assert_eq!(
            parsed["HostConfig"]["RestartPolicy"]["Name"],
            "unless-stopped"
        );
        assert_eq!(parsed["HostConfig"]["Memory"], 2_147_483_648_u64);
        assert_eq!(parsed["HostConfig"]["NanoCpus"], 1_500_000_000_u64);
        assert_eq!(parsed["HostConfig"]["ShmSize"], 67_108_864_u64);
        assert_eq!(parsed["HostConfig"]["PidsLimit"], 512_i64);
    }

    #[test]
    fn create_payload_serializes_spec_command_and_rejects_empty_command() {
        let mut minimal_spec = CreateContainerSpec {
            name: "hermes-minimal".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            command: vec!["custom-bin".to_owned(), "--serve".to_owned()],
            labels: BTreeMap::from([
                (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
                (
                    LABEL_INSTANCE_ID.to_owned(),
                    "11111111-2222-3333-4444-555555555555:hermes-minimal".to_owned(),
                ),
                (
                    LABEL_NODE_ID.to_owned(),
                    "11111111-2222-3333-4444-555555555555".to_owned(),
                ),
            ]),
            env: BTreeMap::new(),
            host_port: 19126,
            data_dir: PathBuf::from("/var/lib/backplane/instances/hermes-minimal"),
            memory_bytes: None,
            cpus: None,
            shm_bytes: None,
            pids_limit: None,
        };

        let bytes = build_create_container_body(&minimal_spec).expect("build create body");
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");
        let obj = parsed
            .as_object()
            .expect("create payload must serialize as a JSON object");

        // Regression guard: Cmd must serialize explicitly from CreateContainerSpec.command
        // without hardcoding an application command inside the Podman transport.
        let cmd = obj
            .get("Cmd")
            .expect("create payload must explicitly include the \"Cmd\" key");
        let args: Vec<&str> = cmd
            .as_array()
            .expect("\"Cmd\" must be a JSON array")
            .iter()
            .map(|value| value.as_str().expect("each \"Cmd\" entry must be a string"))
            .collect();
        assert_eq!(args.as_slice(), &["custom-bin", "--serve"]);

        minimal_spec.command = Vec::new();
        let empty_err =
            build_create_container_body(&minimal_spec).expect_err("empty command must be rejected");
        assert!(matches!(empty_err, PlatformError::InvalidSpec { .. }));
    }

    #[test]
    fn parses_inspect_restart_count_and_image_metadata() {
        let with_top_level = br#"{
            "Id": "cid-1",
            "Name": "/hermes-a",
            "ImageName": "ghcr.io/hermes/hermes-desktop:latest",
            "ImageDigest": "sha256:deadbeef0123456789",
            "RestartCount": 2,
            "State": {"Status": "running"},
            "Config": {
                "Labels": {
                    "org.opencontainers.image.version": "0.9.4",
                    "org.opencontainers.image.created": "2026-12-28T10:00:00Z"
                }
            }
        }"#;
        let parsed = parse_inspect_response(with_top_level).expect("parse inspect");
        assert_eq!(parsed.restart_count, Some(2));
        assert_eq!(parsed.state, "running");
        assert_eq!(parsed.version.as_deref(), Some("0.9.4"));
        assert_eq!(
            parsed.image_digest.as_deref(),
            Some("sha256:deadbeef0123456789")
        );
        assert_eq!(
            parsed.image_created_at.as_deref(),
            Some("2026-12-28T10:00:00Z")
        );

        let with_hermes_label = br#"{
            "Id": "cid-1b",
            "Name": "/hermes-1b",
            "Image": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "State": {"Status": "running"},
            "Config": {
                "Labels": {
                    "hermes.version": "1.0.0-rc1",
                    "org.opencontainers.image.version": "0.9.0"
                }
            }
        }"#;
        let parsed_hermes = parse_inspect_response(with_hermes_label).expect("parse inspect");
        assert_eq!(parsed_hermes.version.as_deref(), Some("1.0.0-rc1"));
        assert_eq!(
            parsed_hermes.image_digest.as_deref(),
            Some("sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );

        let without_restarts = br#"{
            "Id": "cid-2",
            "Name": "/hermes-b",
            "State": {"Status": "running"},
            "Config": {"Labels": {}}
        }"#;
        let parsed_none = parse_inspect_response(without_restarts).expect("parse inspect");
        assert_eq!(parsed_none.restart_count, None);
        assert_eq!(parsed_none.version, None);
        assert_eq!(parsed_none.image_digest, None);
        assert_eq!(parsed_none.image_created_at, None);
    }

    #[test]
    fn parses_podman_version_and_containers() {
        let ver_json = br#"{"Version":"4.9.3","ApiVersion":"4.9.3","OsArch":"linux/amd64"}"#;
        let ver = parse_version_response(ver_json).expect("parse version");
        assert_eq!(ver.version, "4.9.3");
        assert_eq!(ver.api_version.as_deref(), Some("4.9.3"));

        let list_json = br#"[
            {
                "Id": "abc123",
                "Names": ["/hermes-alice"],
                "Image": "ghcr.io/hermes/hermes-desktop:latest",
                "State": "running",
                "Status": "Up 2 hours (healthy)",
                "Labels": {"backplane.url": "https://alice.example.com"},
                "Ports": [{"container_port": 9120, "host_port": 19120, "host_ip": "127.0.0.1", "protocol": "tcp"}]
            },
            {
                "Id": "def456",
                "Names": ["hermes-bob"],
                "Image": "ghcr.io/hermes/hermes-desktop:latest",
                "State": "exited",
                "Status": "Exited (0) 5 minutes ago",
                "Ports": null,
                "Labels": null
            }
        ]"#;

        let containers = parse_containers_response(list_json).expect("parse containers");
        assert_eq!(containers.len(), 2);
        assert_eq!(containers[0].name, "hermes-alice");
        assert_eq!(containers[0].health, Some(HealthStatus::Healthy));
        assert_eq!(containers[0].ports.len(), 1);
        assert_eq!(containers[0].ports[0].container_port, 9120);
        assert_eq!(containers[1].name, "hermes-bob");
        assert_eq!(containers[1].state, "exited");
        assert!(containers[1].ports.is_empty());
    }

    #[test]
    fn rejects_invalid_container_id() {
        assert!(validate_container_id("../etc/passwd").is_err());
        assert!(validate_container_id("foo?all=true").is_err());
        assert!(validate_container_id("").is_err());
        assert!(validate_container_id("hermes-alice").is_ok());
    }

    #[cfg(unix)]
    async fn read_raw_http_request(stream: &mut tokio::net::UnixStream) -> (String, Vec<u8>) {
        use tokio::io::AsyncReadExt;

        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        let header_end = loop {
            let n = stream.read(&mut chunk).await.expect("read request chunk");
            assert!(n > 0, "unexpected EOF while reading HTTP headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };

        let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_length = header_text
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);

        while buf.len() < header_end + content_length {
            let n = stream.read(&mut chunk).await.expect("read body chunk");
            assert!(n > 0, "unexpected EOF while reading HTTP body");
            buf.extend_from_slice(&chunk[..n]);
        }

        let body = buf[header_end..header_end + content_length].to_vec();
        (header_text, body)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn queries_unix_socket_podman_fixture() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::UnixListener;

        let dir = tempfile::tempdir().expect("create tempdir");
        let sock_path = dir.path().join("podman.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.expect("accept client");
                let (req_text, _) = read_raw_http_request(&mut stream).await;

                let body = if req_text.starts_with("GET /v4.0.0/libpod/version ") {
                    r#"{"Version":"5.2.0","ApiVersion":"4.0.0","OsArch":"linux/arm64"}"#
                } else if req_text.starts_with("GET /v4.0.0/libpod/containers/json?all=true ") {
                    r#"[{"Id":"c1","Names":["hermes-test"],"Image":"hermes:1","State":"running","Status":"Up 1m (healthy)","Ports":[]}]"#
                } else {
                    r#"{"error":"unexpected"}"#
                };

                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream
                    .write_all(response.as_bytes())
                    .await
                    .expect("write response");
            }
        });

        let runtime = PodmanRuntime::new(
            RuntimeEndpoint::UnixSocket(sock_path),
            RuntimeKind::PodmanRootless,
        );

        let version = runtime.version().await.expect("query version");
        assert_eq!(version.version, "5.2.0");

        let containers = runtime.list_containers().await.expect("list containers");
        assert_eq!(containers.len(), 1);
        assert_eq!(containers[0].name, "hermes-test");
        assert_eq!(containers[0].health, Some(HealthStatus::Healthy));

        server.await.expect("server task finished");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lifecycle_endpoints_and_label_guard_over_unix_socket() {
        use std::sync::{Arc, Mutex};

        use tokio::io::AsyncWriteExt;
        use tokio::net::UnixListener;

        let dir = tempfile::tempdir().expect("create tempdir");
        let sock_path = dir.path().join("podman-lifecycle.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");
        let seen_requests: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_server = seen_requests.clone();

        let expected_instance_id = "11111111-2222-3333-4444-555555555555:hermes-pilot";
        let inspect_created = format!(
            r#"{{"Id":"cid-managed","Name":"/hermes-pilot","ImageName":"ghcr.io/hermes/hermes-desktop:latest","State":{{"Status":"created"}},"Config":{{"Labels":{{"backplane.managed":"true","backplane.instance-id":"{expected_instance_id}"}}}}}}"#
        );
        let inspect_running = format!(
            r#"{{"Id":"cid-managed","Name":"/hermes-pilot","ImageName":"ghcr.io/hermes/hermes-desktop:latest","State":{{"Status":"running"}},"Config":{{"Labels":{{"backplane.managed":"true","backplane.instance-id":"{expected_instance_id}"}}}}}}"#
        );
        let inspect_unmanaged = r#"{"Id":"cid-unmanaged","Name":"/hermes-dai","ImageName":"ghcr.io/hermes/hermes-desktop:latest","State":{"Status":"running"},"Config":{"Labels":{}}}"#;

        let server = tokio::spawn(async move {
            // Expected requests:
            // 1. POST /v4.0.0/containers/create?name=hermes-pilot
            // 2. GET /v4.0.0/libpod/containers/hermes-pilot/json (created)
            // 3. POST /v4.0.0/containers/cid-managed/start
            // 4. GET /v4.0.0/libpod/containers/hermes-pilot/json (running)
            // 5. POST /v4.0.0/containers/cid-managed/stop
            // 6. GET /v4.0.0/libpod/containers/hermes-pilot/json (running)
            // 7. POST /v4.0.0/containers/cid-managed/restart
            // 8. GET /v4.0.0/libpod/containers/hermes-pilot/json (running)
            // 9. POST /v4.0.0/containers/cid-managed/rename?name=hermes-pilot-backup
            // 10. GET /v4.0.0/libpod/containers/hermes-pilot/json (running)
            // 11. DELETE /v4.0.0/containers/cid-managed?force=true
            // 12. GET /v4.0.0/libpod/containers/hermes-dai/json (unmanaged -> rejected before POST)
            let mut inspect_call = 0u32;
            for _ in 0..12 {
                let (mut stream, _) = listener.accept().await.expect("accept client");
                let (headers, body) = read_raw_http_request(&mut stream).await;
                let first_line = headers.lines().next().unwrap_or("").to_owned();
                let body_str = String::from_utf8_lossy(&body).into_owned();
                seen_server
                    .lock()
                    .expect("lock requests")
                    .push((first_line.clone(), body_str));

                let (status_line, resp_body) = if first_line
                    .starts_with("POST /v4.0.0/containers/create?name=hermes-pilot ")
                {
                    (
                        "HTTP/1.1 201 Created",
                        r#"{"Id":"cid-managed","Warnings":[]}"#,
                    )
                } else if first_line.starts_with("GET /v4.0.0/libpod/containers/hermes-pilot/json ")
                {
                    inspect_call += 1;
                    if inspect_call == 1 {
                        ("HTTP/1.1 200 OK", inspect_created.as_str())
                    } else {
                        ("HTTP/1.1 200 OK", inspect_running.as_str())
                    }
                } else if first_line.starts_with("GET /v4.0.0/libpod/containers/hermes-dai/json ") {
                    ("HTTP/1.1 200 OK", inspect_unmanaged)
                } else if first_line.starts_with("POST /v4.0.0/containers/cid-managed/start ")
                    || first_line.starts_with("POST /v4.0.0/containers/cid-managed/stop ")
                    || first_line.starts_with("POST /v4.0.0/containers/cid-managed/restart ")
                    || first_line.starts_with(
                        "POST /v4.0.0/containers/cid-managed/rename?name=hermes-pilot-backup ",
                    )
                    || first_line.starts_with("DELETE /v4.0.0/containers/cid-managed?force=true ")
                {
                    ("HTTP/1.1 204 No Content", "")
                } else {
                    (
                        "HTTP/1.1 500 Internal Server Error",
                        r#"{"message":"unexpected"}"#,
                    )
                };

                let response = format!(
                    "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream
                    .write_all(response.as_bytes())
                    .await
                    .expect("write response");
            }
        });

        let runtime = PodmanRuntime::new(
            RuntimeEndpoint::UnixSocket(sock_path),
            RuntimeKind::PodmanRootless,
        );

        let created_id = runtime
            .create_container(&sample_create_spec())
            .await
            .expect("create managed container");
        assert_eq!(created_id, "cid-managed");

        runtime
            .start_container("hermes-pilot", expected_instance_id)
            .await
            .expect("start managed container");
        runtime
            .stop_container("hermes-pilot", expected_instance_id)
            .await
            .expect("stop managed container");
        runtime
            .restart_container("hermes-pilot", expected_instance_id)
            .await
            .expect("restart managed container");
        runtime
            .rename_container("hermes-pilot", expected_instance_id, "hermes-pilot-backup")
            .await
            .expect("rename managed container");
        runtime
            .remove_container("hermes-pilot", expected_instance_id, true)
            .await
            .expect("remove managed container");

        let err = runtime
            .stop_container(
                "hermes-dai",
                "11111111-2222-3333-4444-555555555555:hermes-dai",
            )
            .await
            .expect_err("unmanaged container must be rejected by label guard");
        assert!(matches!(err, PlatformError::UnmanagedContainer { .. }));

        server.await.expect("mock podman server finished");

        let captured = seen_requests.lock().expect("lock seen requests");
        assert_eq!(captured.len(), 12);
        assert!(
            captured[0]
                .0
                .starts_with("POST /v4.0.0/containers/create?name=hermes-pilot ")
        );
        let create_json: serde_json::Value =
            serde_json::from_str(&captured[0].1).expect("parse create body");
        assert_eq!(create_json["Cmd"], serde_json::json!(["gateway", "run"]));
        assert_eq!(create_json["Labels"][LABEL_MANAGED], LABEL_MANAGED_TRUE);
        assert!(
            captured
                .iter()
                .all(|(line, _)| !line.contains("/cid-unmanaged/")),
            "unmanaged container must never receive a mutation HTTP call"
        );
    }
}
