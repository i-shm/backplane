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
    CreateContainerSpec, ExecOutput, ExecSpec, RuntimeCapabilities, RuntimeContainer,
    RuntimeEndpoint, RuntimeVersion, UpdateContainerResourcesSpec, validate_container_command,
    validate_create_container_spec, validate_exec_spec, validate_update_container_resources_spec,
    verify_managed_labels,
};

const PODMAN_VERSION_PATH: &str = "/v4.0.0/libpod/version";
const PODMAN_CONTAINERS_PATH: &str = "/v4.0.0/libpod/containers/json?all=true";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_EXEC_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_ERROR_BODY_LEN: usize = 256;
const MAX_CPUS: f64 = 1024.0;
const NANOS_PER_CPU: f64 = 1_000_000_000.0;
const CPU_PERIOD_MICROS: u64 = 100_000;
const MIN_CPU_QUOTA_MICROS: i64 = 1_000;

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
        self.request_bytes_with_timeout(method, uri_path, body, self.timeout)
            .await
    }

    async fn request_bytes_with_timeout(
        &self,
        method: hyper::Method,
        uri_path: &str,
        body: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
        match &self.endpoint {
            RuntimeEndpoint::UnixSocket(socket_path) => {
                let fut = unix_http_request(socket_path, method, uri_path, body);
                tokio::time::timeout(timeout, fut)
                    .await
                    .map_err(|_| PlatformError::Transport {
                        message: format!(
                            "podman request to {uri_path} timed out after {:?}",
                            timeout
                        ),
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

    async fn exec_start_hijacked(
        &self,
        exec_id: &str,
        stdin: &[u8],
        timeout: Duration,
    ) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
        match &self.endpoint {
            RuntimeEndpoint::UnixSocket(socket_path) => {
                let fut = unix_exec_start_hijacked(socket_path, exec_id, stdin);
                tokio::time::timeout(timeout, fut)
                    .await
                    .map_err(|_| PlatformError::Transport {
                        message: format!(
                            "podman exec start for {exec_id} timed out after {:?}",
                            timeout
                        ),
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

    async fn inspect_container_raw(&self, id: &str) -> Result<ParsedInspect, PlatformError> {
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
        parse_inspect_response_detailed(&body)
    }

    async fn inspect_image_metadata(
        &self,
        image_id: &str,
    ) -> Result<ImageInspectMetadata, PlatformError> {
        let safe_id = validate_container_id(image_id)?;
        let path = format!("/v4.0.0/libpod/images/{safe_id}/json");
        let (status, body) = self.request_bytes(hyper::Method::GET, &path, None).await?;
        if status == hyper::StatusCode::NOT_FOUND {
            return Err(PlatformError::NotFound {
                resource: safe_id.to_owned(),
            });
        }
        if !status.is_success() {
            return Err(parse_podman_error(status, &body));
        }
        parse_image_inspect_response(&body)
    }

    async fn inspect_and_verify_managed(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
    ) -> Result<RuntimeContainer, PlatformError> {
        let parsed = self.inspect_container_raw(name_or_id).await?;
        verify_managed_labels(&parsed.container, expected_instance_id)?;
        Ok(parsed.container)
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
        let mut parsed = self.inspect_container_raw(id).await?;
        let needs_image_meta = !parsed.has_explicit_digest
            || parsed.container.image_created_at.is_none()
            || parsed.container.version.is_none();
        let image_id = parsed.image_id.as_deref().filter(|_| needs_image_meta);
        let img_meta = match image_id {
            Some(id) => self.inspect_image_metadata(id).await.ok(),
            None => None,
        };
        if let Some(img_meta) = img_meta {
            if !parsed.has_explicit_digest && img_meta.image_digest.is_some() {
                parsed.container.image_digest = img_meta.image_digest;
            }
            if parsed.container.image_created_at.is_none() {
                parsed.container.image_created_at = img_meta.image_created_at;
            }
            if parsed.container.version.is_none() {
                parsed.container.version = img_meta.version;
            }
            for (key, value) in img_meta.labels {
                parsed.container.labels.entry(key).or_insert(value);
            }
        }
        Ok(parsed.container)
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

    async fn exec_in_container(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        spec: &ExecSpec,
    ) -> Result<ExecOutput, PlatformError> {
        validate_exec_spec(spec)?;
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        let target_id = validate_container_id(&inspected.id)?;

        let create_payload = build_exec_create_body(spec)?;
        let create_path = format!("/v4.0.0/containers/{target_id}/exec");
        let (create_status, create_body) = self
            .request_bytes(hyper::Method::POST, &create_path, Some(create_payload))
            .await?;
        if !create_status.is_success() {
            return Err(parse_podman_error(create_status, &create_body));
        }
        let exec_id = parse_create_response(&create_body)?;
        let safe_exec_id = validate_container_id(&exec_id)?;

        let exec_timeout = self.timeout.max(DEFAULT_EXEC_TIMEOUT);
        let raw_stream = match spec.stdin.as_deref() {
            Some(stdin_bytes) => {
                let (start_status, body) = self
                    .exec_start_hijacked(safe_exec_id, stdin_bytes, exec_timeout)
                    .await?;
                if start_status != hyper::StatusCode::SWITCHING_PROTOCOLS
                    && !start_status.is_success()
                {
                    return Err(parse_podman_error(start_status, &body));
                }
                body
            }
            None => {
                let start_path = format!("/v4.0.0/exec/{safe_exec_id}/start");
                let start_body = br#"{"Detach":false,"Tty":false}"#.to_vec();
                let (start_status, body) = self
                    .request_bytes_with_timeout(
                        hyper::Method::POST,
                        &start_path,
                        Some(start_body),
                        exec_timeout,
                    )
                    .await?;
                if !start_status.is_success() {
                    return Err(parse_podman_error(start_status, &body));
                }
                body
            }
        };

        let (stdout, stderr) = demux_docker_stream(&raw_stream);

        let inspect_path = format!("/v4.0.0/exec/{safe_exec_id}/json");
        let (inspect_status, inspect_body) = self
            .request_bytes(hyper::Method::GET, &inspect_path, None)
            .await?;
        if !inspect_status.is_success() {
            return Err(parse_podman_error(inspect_status, &inspect_body));
        }
        let exit_code = parse_exec_inspect_exit_code(&inspect_body)?;

        Ok(ExecOutput {
            exit_code,
            stdout,
            stderr,
        })
    }

    async fn update_container_resources(
        &self,
        name_or_id: &str,
        expected_instance_id: &str,
        spec: &UpdateContainerResourcesSpec,
    ) -> Result<(), PlatformError> {
        validate_update_container_resources_spec(spec)?;
        let inspected = self
            .inspect_and_verify_managed(name_or_id, expected_instance_id)
            .await?;
        if spec.shm_bytes.is_some() {
            return Err(PlatformError::UnsupportedOperation {
                operation: "runtime.update_container_resources".to_owned(),
                reason: "changing shm_bytes live is not supported by Podman and requires recreating the container".to_owned(),
            });
        }
        let target_id = validate_container_id(&inspected.id)?;
        let payload = build_update_container_resources_body(spec)?;
        let path = format!("/v4.0.0/libpod/containers/{target_id}/update");
        let (status, body) = self
            .request_bytes(hyper::Method::POST, &path, Some(payload))
            .await?;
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

#[cfg(unix)]
async fn unix_exec_start_hijacked(
    socket_path: &Path,
    exec_id: &str,
    stdin: &[u8],
) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    let mut stream = UnixStream::connect(socket_path).await.map_err(|err| {
        PlatformError::RuntimeUnavailable {
            endpoint: socket_path.display().to_string(),
            reason: err.to_string(),
        }
    })?;

    let json_body = r#"{"Detach":false,"Tty":false}"#;
    let request = format!(
        "POST /v4.0.0/exec/{exec_id}/start HTTP/1.1\r\n\
         Host: d\r\n\
         Content-Type: application/json\r\n\
         Connection: Upgrade\r\n\
         Upgrade: tcp\r\n\
         Content-Length: {}\r\n\
         \r\n\
         {json_body}",
        json_body.len()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|err| PlatformError::Transport {
            message: format!("failed writing podman exec start request: {err}"),
        })?;
    stream
        .flush()
        .await
        .map_err(|err| PlatformError::Transport {
            message: format!("failed flushing podman exec start request: {err}"),
        })?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|err| PlatformError::Transport {
                message: format!("failed reading podman exec start headers: {err}"),
            })?;
        if n == 0 {
            return Err(PlatformError::Transport {
                message: "unexpected EOF while reading podman exec start headers".to_owned(),
            });
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return Err(PlatformError::InvalidResponse {
                message: "podman exec start response headers exceeded 64 KiB".to_owned(),
            });
        }
    };

    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let status = parse_http_status_line(&header_text)?;
    let mut body = buf[header_end..].to_vec();

    if status == hyper::StatusCode::SWITCHING_PROTOCOLS {
        if !stdin.is_empty() {
            stream
                .write_all(stdin)
                .await
                .map_err(|err| PlatformError::Transport {
                    message: format!("failed writing stdin to podman exec stream: {err}"),
                })?;
            stream
                .flush()
                .await
                .map_err(|err| PlatformError::Transport {
                    message: format!("failed flushing stdin to podman exec stream: {err}"),
                })?;
        }
        let _ = stream.shutdown().await;
        stream
            .read_to_end(&mut body)
            .await
            .map_err(|err| PlatformError::Transport {
                message: format!("failed reading podman exec output stream: {err}"),
            })?;
    } else if let Some(content_len) = parse_content_length(&header_text) {
        while body.len() < content_len {
            let n = stream
                .read(&mut chunk)
                .await
                .map_err(|err| PlatformError::Transport {
                    message: format!("failed reading podman exec response body: {err}"),
                })?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(content_len);
    } else {
        stream
            .read_to_end(&mut body)
            .await
            .map_err(|err| PlatformError::Transport {
                message: format!("failed reading podman exec response body: {err}"),
            })?;
    }

    Ok((status, body))
}

#[cfg(not(unix))]
async fn unix_exec_start_hijacked(
    _socket_path: &Path,
    _exec_id: &str,
    _stdin: &[u8],
) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
    Err(PlatformError::UnsupportedOperation {
        operation: "unix_socket_exec".to_owned(),
        reason: "Unix domain sockets are not supported on this operating system".to_owned(),
    })
}

#[cfg(unix)]
fn parse_http_status_line(headers: &str) -> Result<hyper::StatusCode, PlatformError> {
    let first_line = headers.lines().next().unwrap_or("");
    let code_str =
        first_line
            .split_whitespace()
            .nth(1)
            .ok_or_else(|| PlatformError::InvalidResponse {
                message: format!("malformed HTTP status line from podman: {first_line:?}"),
            })?;
    let code: u16 = code_str
        .parse()
        .map_err(|_| PlatformError::InvalidResponse {
            message: format!("invalid HTTP status code from podman: {code_str:?}"),
        })?;
    hyper::StatusCode::from_u16(code).map_err(|_| PlatformError::InvalidResponse {
        message: format!("out-of-range HTTP status code from podman: {code}"),
    })
}

#[cfg(unix)]
fn parse_content_length(headers: &str) -> Option<usize> {
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            value.trim().parse::<usize>().ok()
        } else {
            None
        }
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

#[derive(Debug, Serialize)]
struct CompatExecCreateRequest {
    #[serde(rename = "AttachStdin")]
    attach_stdin: bool,
    #[serde(rename = "AttachStdout")]
    attach_stdout: bool,
    #[serde(rename = "AttachStderr")]
    attach_stderr: bool,
    #[serde(rename = "Tty")]
    tty: bool,
    #[serde(rename = "User", skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(rename = "Cmd")]
    cmd: Vec<String>,
    #[serde(rename = "Env")]
    env: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawExecInspectResponse {
    #[serde(rename = "ExitCode", alias = "exit_code", default)]
    exit_code: Option<i64>,
}

#[derive(Debug, Serialize)]
struct CompatUpdateContainerMemory {
    limit: u64,
}

#[derive(Debug, Serialize)]
struct CompatUpdateContainerCpu {
    period: u64,
    quota: i64,
}

#[derive(Debug, Serialize)]
struct CompatUpdateContainerPids {
    limit: i64,
}

#[derive(Debug, Serialize)]
struct CompatUpdateContainerRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    memory: Option<CompatUpdateContainerMemory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<CompatUpdateContainerCpu>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pids: Option<CompatUpdateContainerPids>,
}

#[derive(Debug, Deserialize)]
struct RawPodmanError {
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    cause: Option<String>,
}

fn build_exec_create_body(spec: &ExecSpec) -> Result<Vec<u8>, PlatformError> {
    validate_exec_spec(spec)?;
    let body = CompatExecCreateRequest {
        attach_stdin: spec.stdin.is_some(),
        attach_stdout: true,
        attach_stderr: true,
        tty: false,
        user: spec.user.as_deref().map(|u| u.trim().to_owned()),
        cmd: if spec.cmd.first().is_some_and(|c| c == "/opt/hermes/bin/hermes") {
            let mut wrapped = vec![
                "/usr/bin/env".to_owned(),
                "HERMES_SITE=/opt/hermes".to_owned(),
                "HERMES_HOME=/opt/data".to_owned(),
                "HOME=/opt/data".to_owned(),
                "PATH=/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin".to_owned(),
            ];
            wrapped.extend(spec.cmd.iter().cloned());
            wrapped
        } else {
            spec.cmd.clone()
        },
        // Podman's exec API starts with only the environment supplied here. The
        // Hermes image launcher needs HERMES_SITE/PATH/HERMES_HOME to import its
        // CLI modules when Backplane runs `hermes` inside a managed container.
        env: vec![
            "HERMES_HOME=/opt/data".to_owned(),
            "HERMES_SITE=/opt/hermes".to_owned(),
            "HERMES_PYTHON=/opt/hermes/.venv/bin/python".to_owned(),
            "HERMES_GATEWAY_DISABLE_PROMPTS=1".to_owned(),
            "PATH=/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".to_owned(),
            "HOME=/opt/data".to_owned(),
        ],
    };
    serde_json::to_vec(&body).map_err(|err| PlatformError::InvalidSpec {
        reason: format!("failed to serialize exec create body: {err}"),
    })
}

fn parse_exec_inspect_exit_code(body: &[u8]) -> Result<i64, PlatformError> {
    let raw: RawExecInspectResponse =
        serde_json::from_slice(body).map_err(|err| PlatformError::InvalidResponse {
            message: format!("failed to parse podman exec inspect JSON: {err}"),
        })?;
    raw.exit_code.ok_or_else(|| PlatformError::InvalidResponse {
        message: "podman exec inspect response missing ExitCode field".to_owned(),
    })
}

/// Demultiplexes a Docker/Podman multiplexed attach stream into `(stdout, stderr)`.
///
/// Falls back to treating `raw` as plain `stdout` if it is not framed with valid 8-byte stream
/// headers.
pub(crate) fn demux_docker_stream(raw: &[u8]) -> (String, String) {
    if raw.is_empty() {
        return (String::new(), String::new());
    }

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut pos = 0usize;

    while pos + 8 <= raw.len() {
        let stream_type = raw[pos];
        if !matches!(stream_type, 0..=2)
            || raw[pos + 1] != 0
            || raw[pos + 2] != 0
            || raw[pos + 3] != 0
        {
            return (String::from_utf8_lossy(raw).into_owned(), String::new());
        }
        let frame_len =
            u32::from_be_bytes([raw[pos + 4], raw[pos + 5], raw[pos + 6], raw[pos + 7]]) as usize;
        let payload_start = pos + 8;
        let Some(payload_end) = payload_start.checked_add(frame_len) else {
            return (String::from_utf8_lossy(raw).into_owned(), String::new());
        };
        if payload_end > raw.len() {
            return (String::from_utf8_lossy(raw).into_owned(), String::new());
        }
        let slice = &raw[payload_start..payload_end];
        match stream_type {
            1 => stdout.extend_from_slice(slice),
            2 => stderr.extend_from_slice(slice),
            _ => {}
        }
        pos = payload_end;
    }

    if pos != raw.len() {
        return (String::from_utf8_lossy(raw).into_owned(), String::new());
    }

    (
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

fn cpus_to_period_and_quota(
    cpus: Option<f64>,
) -> Result<(Option<u64>, Option<i64>), PlatformError> {
    let Some(cores) = cpus else {
        return Ok((None, None));
    };
    if !cores.is_finite() || cores <= 0.0 || cores > MAX_CPUS {
        return Err(PlatformError::InvalidSpec {
            reason: format!("cpus must be finite and in (0, {MAX_CPUS}], got {cores}"),
        });
    }
    let quota = (cores * (CPU_PERIOD_MICROS as f64)).round() as i64;
    Ok((
        Some(CPU_PERIOD_MICROS),
        Some(quota.max(MIN_CPU_QUOTA_MICROS)),
    ))
}

/// Builds the Docker-compatible `/v4.0.0/containers/{id}/update` JSON body from
/// [`UpdateContainerResourcesSpec`].
pub(crate) fn build_update_container_resources_body(
    spec: &UpdateContainerResourcesSpec,
) -> Result<Vec<u8>, PlatformError> {
    validate_update_container_resources_spec(spec)?;
    if spec.shm_bytes.is_some() {
        return Err(PlatformError::UnsupportedOperation {
            operation: "runtime.update_container_resources".to_owned(),
            reason: "changing shm_bytes live is not supported by Podman and requires recreating the container".to_owned(),
        });
    }
    let (cpu_period, cpu_quota) = cpus_to_period_and_quota(spec.cpus)?;
    let body = CompatUpdateContainerRequest {
        memory: spec
            .memory_bytes
            .map(|limit| CompatUpdateContainerMemory { limit }),
        cpu: match (cpu_period, cpu_quota) {
            (Some(period), Some(quota)) => Some(CompatUpdateContainerCpu { period, quota }),
            _ => None,
        },
        pids: spec
            .pids_limit
            .map(|limit| CompatUpdateContainerPids { limit }),
    };
    serde_json::to_vec(&body).map_err(|err| PlatformError::InvalidSpec {
        reason: format!("failed to serialize container update body: {err}"),
    })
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

#[derive(Debug)]
struct ParsedInspect {
    container: RuntimeContainer,
    image_id: Option<String>,
    has_explicit_digest: bool,
}

#[derive(Debug, Deserialize)]
struct RawPodmanImageInspect {
    #[serde(rename = "Id", alias = "id", default)]
    id: Option<String>,
    #[serde(rename = "Digest", alias = "digest", default)]
    digest: Option<String>,
    #[serde(rename = "RepoDigests", alias = "repo_digests", default)]
    repo_digests: Option<Vec<String>>,
    #[serde(rename = "Created", alias = "created", default)]
    created: Option<String>,
    #[serde(rename = "Labels", alias = "labels", default)]
    labels: Option<BTreeMap<String, String>>,
    #[serde(rename = "Config", alias = "config", default)]
    config: Option<RawInspectConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImageInspectMetadata {
    pub(crate) version: Option<String>,
    pub(crate) image_digest: Option<String>,
    pub(crate) image_created_at: Option<String>,
    pub(crate) labels: BTreeMap<String, String>,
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

#[cfg(test)]
pub(crate) fn parse_inspect_response(body: &[u8]) -> Result<RuntimeContainer, PlatformError> {
    parse_inspect_response_detailed(body).map(|parsed| parsed.container)
}

fn parse_inspect_response_detailed(body: &[u8]) -> Result<ParsedInspect, PlatformError> {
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
    let has_explicit_digest = raw
        .image_digest
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let raw_image_id = raw
        .image_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let image_digest = normalize_image_digest(raw.image_digest, raw.image_id);
    let image_created_at = extract_image_created(raw.image_created, &labels);

    Ok(ParsedInspect {
        container: RuntimeContainer {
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
        },
        image_id: raw_image_id,
        has_explicit_digest,
    })
}

pub(crate) fn parse_image_inspect_response(
    body: &[u8],
) -> Result<ImageInspectMetadata, PlatformError> {
    let raw: RawPodmanImageInspect =
        serde_json::from_slice(body).map_err(|err| PlatformError::InvalidResponse {
            message: format!("failed to parse podman image inspect JSON: {err}"),
        })?;

    let mut labels = raw.labels.unwrap_or_default();
    if let Some(cfg_labels) = raw.config.and_then(|c| c.labels) {
        for (key, value) in cfg_labels {
            labels.entry(key).or_insert(value);
        }
    }

    let repo_digest = raw
        .repo_digests
        .unwrap_or_default()
        .into_iter()
        .find_map(|entry| {
            let (_, digest) = entry.split_once('@')?;
            let trimmed = digest.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        });

    let explicit_digest = raw
        .digest
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or(repo_digest);
    let image_digest = normalize_image_digest(explicit_digest, raw.id);
    let image_created_at = extract_image_created(raw.created, &labels);
    let version = extract_version_from_labels(&labels);

    Ok(ImageInspectMetadata {
        version,
        image_digest,
        image_created_at,
        labels,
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

    #[test]
    fn builds_update_resources_body_and_demuxes_docker_stream() {
        let spec = UpdateContainerResourcesSpec {
            memory_bytes: Some(4 * 1024 * 1024 * 1024),
            cpus: Some(1.5),
            shm_bytes: None,
            pids_limit: Some(512),
        };
        let bytes = build_update_container_resources_body(&spec).expect("build update body");
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("valid JSON");
        assert_eq!(parsed["memory"]["limit"], 4_294_967_296_u64);
        assert_eq!(parsed["cpu"]["period"], 100_000_u64);
        assert_eq!(parsed["cpu"]["quota"], 150_000_i64);
        assert_eq!(parsed["pids"]["limit"], 512_i64);

        let shm_spec = UpdateContainerResourcesSpec {
            shm_bytes: Some(512 * 1024 * 1024),
            ..Default::default()
        };
        let err = build_update_container_resources_body(&shm_spec)
            .expect_err("shm live update must be rejected");
        assert!(matches!(err, PlatformError::UnsupportedOperation { .. }));

        let mut framed = Vec::new();
        let out_payload = b"hello stdout\n";
        framed.extend_from_slice(&[1, 0, 0, 0]);
        framed.extend_from_slice(&(out_payload.len() as u32).to_be_bytes());
        framed.extend_from_slice(out_payload);
        let err_payload = b"warn stderr\n";
        framed.extend_from_slice(&[2, 0, 0, 0]);
        framed.extend_from_slice(&(err_payload.len() as u32).to_be_bytes());
        framed.extend_from_slice(err_payload);

        let (stdout, stderr) = demux_docker_stream(&framed);
        assert_eq!(stdout, "hello stdout\n");
        assert_eq!(stderr, "warn stderr\n");

        let (plain_out, plain_err) = demux_docker_stream(b"unframed plain output");
        assert_eq!(plain_out, "unframed plain output");
        assert!(plain_err.is_empty());

        let img_json = br#"{
            "Id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "RepoDigests": ["ghcr.io/hermes/hermes-desktop@sha256:feedface"],
            "Created": "2026-12-29T08:00:00Z",
            "Config": {"Labels": {"org.opencontainers.image.version": "2.1.0"}}
        }"#;
        let img_meta = parse_image_inspect_response(img_json).expect("parse image inspect");
        assert_eq!(img_meta.image_digest.as_deref(), Some("sha256:feedface"));
        assert_eq!(
            img_meta.image_created_at.as_deref(),
            Some("2026-12-29T08:00:00Z")
        );
        assert_eq!(img_meta.version.as_deref(), Some("2.1.0"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exec_update_resources_and_image_inspect_over_unix_socket() {
        use std::sync::{Arc, Mutex};

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::UnixListener;

        let dir = tempfile::tempdir().expect("create tempdir");
        let sock_path = dir.path().join("podman-exec-update.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");
        let captured_stdin: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let stdin_server = captured_stdin.clone();

        let expected_instance_id = "11111111-2222-3333-4444-555555555555:hermes-pilot";
        let image_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let inspect_with_image = format!(
            r#"{{"Id":"cid-managed","Name":"/hermes-pilot","Image":"{image_id}","ImageName":"ghcr.io/hermes/hermes-desktop:latest","State":{{"Status":"running"}},"Config":{{"Labels":{{"backplane.managed":"true","backplane.instance-id":"{expected_instance_id}"}}}}}}"#
        );
        let image_inspect = format!(
            r#"{{"Id":"{image_id}","Digest":"sha256:beefcafe","Created":"2026-12-29T09:30:00Z","Labels":{{"hermes.version":"1.9.0"}}}}"#
        );

        let server = tokio::spawn(async move {
            // 1. GET container inspect
            // 2. GET image inspect (enrichment)
            // 3. GET container inspect (exec label guard)
            // 4. POST exec create
            // 5. POST exec start (101 UPGRADED + stdin + multiplexed stdout)
            // 6. GET exec inspect
            // 7. GET container inspect (update label guard)
            // 8. POST container update
            for _ in 0..8 {
                let (mut stream, _) = listener.accept().await.expect("accept client");
                let (headers, body) = read_raw_http_request(&mut stream).await;
                let first_line = headers.lines().next().unwrap_or("").to_owned();

                if first_line.starts_with("POST /v4.0.0/exec/exec-123/start ") {
                    let upgrade_resp =
                        "HTTP/1.1 101 UPGRADED\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n\r\n";
                    stream
                        .write_all(upgrade_resp.as_bytes())
                        .await
                        .expect("write 101");
                    let mut stdin_buf = Vec::new();
                    stream
                        .read_to_end(&mut stdin_buf)
                        .await
                        .expect("read hijacked stdin");
                    *stdin_server.lock().expect("lock stdin") = stdin_buf;

                    let mut frame = vec![1u8, 0, 0, 0];
                    let msg = b"password updated\n";
                    frame.extend_from_slice(&(msg.len() as u32).to_be_bytes());
                    frame.extend_from_slice(msg);
                    stream.write_all(&frame).await.expect("write framed stdout");
                    let _ = stream.shutdown().await;
                    continue;
                }

                let (status_line, resp_body) =
                    if first_line.starts_with("GET /v4.0.0/libpod/containers/hermes-pilot/json ") {
                        ("HTTP/1.1 200 OK", inspect_with_image.as_str())
                    } else if first_line
                        .starts_with(&format!("GET /v4.0.0/libpod/images/{image_id}/json "))
                    {
                        ("HTTP/1.1 200 OK", image_inspect.as_str())
                    } else if first_line.starts_with("POST /v4.0.0/containers/cid-managed/exec ") {
                        let parsed: serde_json::Value =
                            serde_json::from_slice(&body).expect("exec create body");
                        assert_eq!(parsed["AttachStdin"], true);
                        assert_eq!(parsed["User"], "hermes");
                        assert_eq!(
                            parsed["Cmd"],
                            serde_json::json!([
                                "hermes",
                                "webapp",
                                "password",
                                "--username",
                                "admin",
                                "--password-stdin"
                            ])
                        );
                        ("HTTP/1.1 201 Created", r#"{"Id":"exec-123"}"#)
                    } else if first_line.starts_with("GET /v4.0.0/exec/exec-123/json ") {
                        ("HTTP/1.1 200 OK", r#"{"Running":false,"ExitCode":0}"#)
                    } else if first_line
                        .starts_with("POST /v4.0.0/libpod/containers/cid-managed/update ")
                    {
                        let parsed: serde_json::Value =
                            serde_json::from_slice(&body).expect("update body");
                        assert_eq!(parsed["memory"]["limit"], 3_221_225_472_u64);
                        assert_eq!(parsed["cpu"]["period"], 100_000_u64);
                        assert_eq!(parsed["cpu"]["quota"], 200_000_i64);
                        assert_eq!(parsed["pids"]["limit"], 768_i64);
                        ("HTTP/1.1 201 Created", r#"{"ID":"cid-managed"}"#)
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

        let inspected = runtime
            .inspect_container("hermes-pilot")
            .await
            .expect("inspect enriched via image inspect");
        assert_eq!(inspected.image_digest.as_deref(), Some("sha256:beefcafe"));
        assert_eq!(
            inspected.image_created_at.as_deref(),
            Some("2026-12-29T09:30:00Z")
        );
        assert_eq!(inspected.version.as_deref(), Some("1.9.0"));

        let exec_out = runtime
            .exec_in_container(
                "hermes-pilot",
                expected_instance_id,
                &ExecSpec {
                    cmd: vec![
                        "hermes".to_owned(),
                        "webapp".to_owned(),
                        "password".to_owned(),
                        "--username".to_owned(),
                        "admin".to_owned(),
                        "--password-stdin".to_owned(),
                    ],
                    user: Some("hermes".to_owned()),
                    stdin: Some(b"s3cr3t-pass\n".to_vec()),
                },
            )
            .await
            .expect("exec in container");
        assert_eq!(exec_out.exit_code, 0);
        assert_eq!(exec_out.stdout, "password updated\n");
        assert_eq!(
            captured_stdin
                .lock()
                .expect("lock captured stdin")
                .as_slice(),
            b"s3cr3t-pass\n"
        );

        runtime
            .update_container_resources(
                "hermes-pilot",
                expected_instance_id,
                &UpdateContainerResourcesSpec {
                    memory_bytes: Some(3 * 1024 * 1024 * 1024),
                    cpus: Some(2.0),
                    shm_bytes: None,
                    pids_limit: Some(768),
                },
            )
            .await
            .expect("live resource update succeeds");

        server.await.expect("mock podman server finished");
    }
}
