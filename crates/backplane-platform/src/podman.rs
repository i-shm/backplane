//! Podman REST API client speaking HTTP/1.1 over a Unix domain socket.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use backplane_domain::{HealthStatus, PortMapping, RuntimeKind};
use serde::Deserialize;

use crate::ContainerRuntime;
use crate::error::PlatformError;
use crate::types::{RuntimeCapabilities, RuntimeContainer, RuntimeEndpoint, RuntimeVersion};

const PODMAN_VERSION_PATH: &str = "/v4.0.0/libpod/version";
const PODMAN_CONTAINERS_PATH: &str = "/v4.0.0/libpod/containers/json?all=true";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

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

    async fn get_json_bytes(
        &self,
        uri_path: &str,
    ) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
        match &self.endpoint {
            RuntimeEndpoint::UnixSocket(socket_path) => {
                let fut = unix_http_get(socket_path, uri_path);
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
                reason: "only Unix socket Podman transport is implemented in Phase 1".to_owned(),
            }),
        }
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
        RuntimeCapabilities::read_only_podman()
    }

    async fn version(&self) -> Result<RuntimeVersion, PlatformError> {
        let (status, body) = self.get_json_bytes(PODMAN_VERSION_PATH).await?;
        if !status.is_success() {
            return Err(PlatformError::InvalidResponse {
                message: format!("podman version endpoint returned HTTP {status}"),
            });
        }
        parse_version_response(&body)
    }

    async fn list_containers(&self) -> Result<Vec<RuntimeContainer>, PlatformError> {
        let (status, body) = self.get_json_bytes(PODMAN_CONTAINERS_PATH).await?;
        if !status.is_success() {
            return Err(PlatformError::InvalidResponse {
                message: format!("podman containers endpoint returned HTTP {status}"),
            });
        }
        parse_containers_response(&body)
    }

    async fn inspect_container(&self, id: &str) -> Result<RuntimeContainer, PlatformError> {
        let safe_id = validate_container_id(id)?;
        let path = format!("/v4.0.0/libpod/containers/{safe_id}/json");
        let (status, body) = self.get_json_bytes(&path).await?;
        if status == hyper::StatusCode::NOT_FOUND {
            return Err(PlatformError::NotFound {
                resource: safe_id.to_owned(),
            });
        }
        if !status.is_success() {
            return Err(PlatformError::InvalidResponse {
                message: format!("podman inspect endpoint returned HTTP {status}"),
            });
        }
        parse_inspect_response(&body)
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
async fn unix_http_get(
    socket_path: &Path,
    uri_path: &str,
) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
    use http_body_util::{BodyExt, Empty};
    use hyper::body::Bytes;
    use hyper::client::conn::http1;
    use hyper::{Method, Request};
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

    let request = Request::builder()
        .method(Method::GET)
        .uri(uri_path)
        .header(hyper::header::HOST, "d")
        .header(hyper::header::ACCEPT, "application/json")
        .body(Empty::<Bytes>::new())
        .map_err(|err| PlatformError::Transport {
            message: format!("failed to build podman request: {err}"),
        })?;

    let response = sender
        .send_request(request)
        .await
        .map_err(|err| PlatformError::Transport {
            message: format!("podman GET {uri_path} failed: {err}"),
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
async fn unix_http_get(
    _socket_path: &Path,
    _uri_path: &str,
) -> Result<(hyper::StatusCode, Vec<u8>), PlatformError> {
    Err(PlatformError::UnsupportedOperation {
        operation: "unix_socket_http".to_owned(),
        reason: "Unix domain sockets are not supported on this operating system".to_owned(),
    })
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

            RuntimeContainer {
                id: raw.id,
                name,
                image: raw.image.unwrap_or_default(),
                state: raw.state.unwrap_or_else(|| "unknown".to_owned()),
                status_text: raw.status.filter(|s| !s.trim().is_empty()),
                health,
                ports,
                labels: raw.labels.unwrap_or_default(),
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

    let (state_str, health_str) = match raw.state {
        Some(state) => (
            state.status.unwrap_or_else(|| "unknown".to_owned()),
            state.health.and_then(|h| h.status),
        ),
        None => ("unknown".to_owned(), None),
    };

    let (config_image, labels) = match raw.config {
        Some(cfg) => (cfg.image, cfg.labels.unwrap_or_default()),
        None => (None, BTreeMap::new()),
    };

    let image = raw.image_name.or(config_image).unwrap_or_default();
    let health = parse_health(health_str.as_deref(), None);

    Ok(RuntimeContainer {
        id: raw.id,
        name,
        image,
        state: state_str,
        status_text: None,
        health,
        ports: Vec::new(),
        labels,
    })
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
    use super::*;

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
    #[tokio::test]
    async fn queries_unix_socket_podman_fixture() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::UnixListener;

        let dir = tempfile::tempdir().expect("create tempdir");
        let sock_path = dir.path().join("podman.sock");
        let listener = UnixListener::bind(&sock_path).expect("bind unix socket");

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.expect("accept client");
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.expect("read request");
                let req_text = String::from_utf8_lossy(&buf[..n]);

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
}
