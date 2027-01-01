//! HTTP client delivering authenticated heartbeats and job execution reports to `backplane-control`.
//!
//! Supports per-node HMAC-SHA256 authentication (`X-Backplane-Node`, `X-Backplane-Timestamp`,
//! `X-Backplane-Nonce`, `X-Backplane-Signature`) when an `agent_secret` is configured, and falls
//! back to legacy global Bearer token authentication (`Authorization: Bearer <token>`) otherwise.

use std::fmt;
use std::time::Duration;

use backplane_domain::{
    AGENT_HEADER_NODE, AGENT_HEADER_NONCE, AGENT_HEADER_SIGNATURE, AGENT_HEADER_TIMESTAMP,
    AgentHeartbeat, HeartbeatAck, JobResultRequest, NodeId, sign_agent_request,
};
use chrono::Utc;
use uuid::Uuid;

use crate::config::AgentConfig;
use crate::error::AgentError;

const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ERROR_BODY_LEN: usize = 512;
const JOB_RESULT_RETRY_DELAYS_MS: [u64; 2] = [200, 500];

#[derive(Clone)]
enum AgentClientAuth {
    LegacyBearer { token: String },
    PerNodeHmac { node_id: NodeId, secret: String },
}

impl fmt::Debug for AgentClientAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LegacyBearer { .. } => f
                .debug_struct("LegacyBearer")
                .field("token", &"[REDACTED]")
                .finish(),
            Self::PerNodeHmac { node_id, .. } => f
                .debug_struct("PerNodeHmac")
                .field("node_id", node_id)
                .field("secret", &"[REDACTED]")
                .finish(),
        }
    }
}

/// HTTP client configured to post [`AgentHeartbeat`] and [`JobResultRequest`] payloads to the control plane.
#[derive(Clone)]
pub struct HeartbeatClient {
    http: reqwest::Client,
    base_url: String,
    heartbeat_url: String,
    auth: AgentClientAuth,
}

impl fmt::Debug for HeartbeatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeartbeatClient")
            .field("heartbeat_url", &self.heartbeat_url)
            .field("auth", &self.auth)
            .finish()
    }
}

impl HeartbeatClient {
    /// Builds a [`HeartbeatClient`] from [`AgentConfig`], selecting per-node HMAC-SHA256 signing
    /// when `agent_secret` is set and falling back to legacy Bearer auth otherwise.
    ///
    /// # Errors
    /// Returns [`AgentError::InvalidConfig`] when neither credential is configured or
    /// [`AgentError::Http`] if the HTTP client cannot be constructed.
    pub fn from_config(config: &AgentConfig) -> Result<Self, AgentError> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_HTTP_TIMEOUT)
            .build()?;
        Self::with_client_from_config(http, config)
    }

    /// Builds a [`HeartbeatClient`] from [`AgentConfig`] using a caller-supplied [`reqwest::Client`].
    ///
    /// # Errors
    /// Returns [`AgentError::InvalidConfig`] when neither `agent_secret` nor `agent_token` is set.
    pub fn with_client_from_config(
        http: reqwest::Client,
        config: &AgentConfig,
    ) -> Result<Self, AgentError> {
        if let Some(secret) = config.effective_agent_secret() {
            return Ok(Self::with_per_node_client(
                http,
                &config.control_url,
                config.node_id,
                secret,
            ));
        }
        if let Some(token) = config.effective_agent_token() {
            return Ok(Self::with_client(http, &config.control_url, token));
        }
        Err(AgentError::InvalidConfig {
            message: "either agent_secret or agent_token must be configured".to_owned(),
        })
    }

    /// Builds a legacy Bearer-authenticated [`HeartbeatClient`] with the default timeout.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] if the underlying HTTP client cannot be constructed.
    pub fn new(control_url: &str, agent_token: impl Into<String>) -> Result<Self, AgentError> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_HTTP_TIMEOUT)
            .build()?;
        Ok(Self::with_client(http, control_url, agent_token))
    }

    /// Builds a per-node HMAC-SHA256 authenticated [`HeartbeatClient`] with the default timeout.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] if the underlying HTTP client cannot be constructed.
    pub fn new_per_node(
        control_url: &str,
        node_id: NodeId,
        agent_secret: impl Into<String>,
    ) -> Result<Self, AgentError> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_HTTP_TIMEOUT)
            .build()?;
        Ok(Self::with_per_node_client(
            http,
            control_url,
            node_id,
            agent_secret,
        ))
    }

    /// Builds a legacy Bearer-authenticated [`HeartbeatClient`] using a caller-supplied
    /// [`reqwest::Client`].
    #[must_use]
    pub fn with_client(
        http: reqwest::Client,
        control_url: &str,
        agent_token: impl Into<String>,
    ) -> Self {
        let base = control_url.trim().trim_end_matches('/').to_owned();
        let heartbeat_url = format!("{base}/api/v1/agents/heartbeat");
        Self {
            http,
            base_url: base,
            heartbeat_url,
            auth: AgentClientAuth::LegacyBearer {
                token: agent_token.into(),
            },
        }
    }

    /// Builds a per-node HMAC-SHA256 authenticated [`HeartbeatClient`] using a caller-supplied
    /// [`reqwest::Client`].
    #[must_use]
    pub fn with_per_node_client(
        http: reqwest::Client,
        control_url: &str,
        node_id: NodeId,
        agent_secret: impl Into<String>,
    ) -> Self {
        let base = control_url.trim().trim_end_matches('/').to_owned();
        let heartbeat_url = format!("{base}/api/v1/agents/heartbeat");
        Self {
            http,
            base_url: base,
            heartbeat_url,
            auth: AgentClientAuth::PerNodeHmac {
                node_id,
                secret: agent_secret.into(),
            },
        }
    }

    /// Sends a single [`AgentHeartbeat`] via `POST /api/v1/agents/heartbeat` with per-node HMAC
    /// headers (when configured) or legacy Bearer auth, and parses the returned [`HeartbeatAck`]
    /// containing zero or more claimed jobs.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] on transport failure, [`AgentError::ControlPlaneRejected`]
    /// on non-2xx HTTP status, or [`AgentError::InvalidResponse`] on malformed JSON.
    pub async fn send_heartbeat(
        &self,
        heartbeat: &AgentHeartbeat,
    ) -> Result<HeartbeatAck, AgentError> {
        let body_bytes =
            serde_json::to_vec(heartbeat).map_err(|err| AgentError::InvalidResponse {
                message: format!("failed to encode heartbeat JSON: {err}"),
            })?;
        let path_and_query = extract_path_and_query(&self.heartbeat_url)?;

        let req = self
            .http
            .post(&self.heartbeat_url)
            .header(reqwest::header::CONTENT_TYPE, "application/json");
        let req = self.apply_auth(req, "POST", &path_and_query, &body_bytes);
        let response = req.body(body_bytes).send().await?;

        let status = response.status();
        if status.is_success() {
            let bytes = response.bytes().await?;
            let ack: HeartbeatAck =
                serde_json::from_slice(&bytes).map_err(|err| AgentError::InvalidResponse {
                    message: format!("failed to decode heartbeat ack JSON: {err}"),
                })?;
            return Ok(ack);
        }

        let body_text = response.text().await.unwrap_or_default();
        let truncated = truncate_utf8(&body_text, MAX_ERROR_BODY_LEN);
        Err(AgentError::ControlPlaneRejected {
            status: status.as_u16(),
            body: truncated,
        })
    }

    /// Posts the terminal execution result for `job_id` to `POST /api/v1/agents/jobs/{job_id}/result`.
    ///
    /// Retries transient transport/5xx/429 errors a bounded number of times, minting a fresh
    /// timestamp and nonce on each attempt; 4xx validation errors fail immediately without retry.
    ///
    /// # Errors
    /// Returns [`AgentError`] if `job_id` is invalid, transport fails across retries, or the
    /// control plane rejects the report.
    pub async fn post_job_result(
        &self,
        job_id: &str,
        result: &JobResultRequest,
    ) -> Result<(), AgentError> {
        let safe_job_id = validate_job_id(job_id)?;
        let url = format!("{}/api/v1/agents/jobs/{safe_job_id}/result", self.base_url);
        let path_and_query = extract_path_and_query(&url)?;
        let body_bytes = serde_json::to_vec(result).map_err(|err| AgentError::InvalidResponse {
            message: format!("failed to encode job result JSON: {err}"),
        })?;

        let mut retry_idx = 0;
        loop {
            let attempt_outcome = self
                .post_job_result_once(&url, &path_and_query, &body_bytes)
                .await;
            match attempt_outcome {
                Ok(()) => return Ok(()),
                Err(err) if err.is_retryable() && retry_idx < JOB_RESULT_RETRY_DELAYS_MS.len() => {
                    let delay = Duration::from_millis(JOB_RESULT_RETRY_DELAYS_MS[retry_idx]);
                    retry_idx += 1;
                    tracing::warn!(
                        job_id = %safe_job_id,
                        retry_in_ms = delay.as_millis(),
                        error = %err,
                        "retrying transient job result submission error"
                    );
                    tokio::time::sleep(delay).await;
                }
                Err(err) => return Err(err),
            }
        }
    }

    async fn post_job_result_once(
        &self,
        url: &str,
        path_and_query: &str,
        body_bytes: &[u8],
    ) -> Result<(), AgentError> {
        let req = self
            .http
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json");
        let req = self.apply_auth(req, "POST", path_and_query, body_bytes);
        let response = req.body(body_bytes.to_vec()).send().await?;

        let status = response.status();
        if status.is_success() {
            return Ok(());
        }

        let body_text = response.text().await.unwrap_or_default();
        let truncated = truncate_utf8(&body_text, MAX_ERROR_BODY_LEN);
        Err(AgentError::ControlPlaneRejected {
            status: status.as_u16(),
            body: truncated,
        })
    }

    fn apply_auth(
        &self,
        req: reqwest::RequestBuilder,
        method: &str,
        path_and_query: &str,
        body_bytes: &[u8],
    ) -> reqwest::RequestBuilder {
        match &self.auth {
            AgentClientAuth::LegacyBearer { token } => req.bearer_auth(token),
            AgentClientAuth::PerNodeHmac { node_id, secret } => {
                let timestamp = Utc::now().timestamp().to_string();
                let nonce = Uuid::new_v4().to_string();
                let signature = sign_agent_request(
                    secret,
                    method,
                    path_and_query,
                    &timestamp,
                    &nonce,
                    body_bytes,
                );
                req.header(AGENT_HEADER_NODE, node_id.to_string())
                    .header(AGENT_HEADER_TIMESTAMP, timestamp)
                    .header(AGENT_HEADER_NONCE, nonce)
                    .header(AGENT_HEADER_SIGNATURE, signature)
            }
        }
    }
}

fn extract_path_and_query(url: &str) -> Result<String, AgentError> {
    let parsed = reqwest::Url::parse(url).map_err(|err| AgentError::InvalidConfig {
        message: format!("invalid control-plane URL '{url}': {err}"),
    })?;
    let mut path_and_query = parsed.path().to_owned();
    if let Some(query) = parsed.query() {
        path_and_query.push('?');
        path_and_query.push_str(query);
    }
    Ok(path_and_query)
}

fn validate_job_id(job_id: &str) -> Result<&str, AgentError> {
    let trimmed = job_id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(AgentError::InvalidResponse {
            message: format!("invalid job identifier received from control plane: {job_id:?}"),
        });
    }
    Ok(trimmed)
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
