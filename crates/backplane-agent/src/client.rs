//! HTTP client delivering authenticated heartbeats and job execution reports to `backplane-control`.

use std::fmt;
use std::time::Duration;

use backplane_domain::{AgentHeartbeat, HeartbeatAck, JobResultRequest};

use crate::error::AgentError;

const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ERROR_BODY_LEN: usize = 512;
const JOB_RESULT_RETRY_DELAYS_MS: [u64; 2] = [200, 500];

/// HTTP client configured to post [`AgentHeartbeat`] and [`JobResultRequest`] payloads to the control plane.
#[derive(Clone)]
pub struct HeartbeatClient {
    http: reqwest::Client,
    base_url: String,
    heartbeat_url: String,
    agent_token: String,
}

impl fmt::Debug for HeartbeatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeartbeatClient")
            .field("heartbeat_url", &self.heartbeat_url)
            .field("agent_token", &"[REDACTED]")
            .finish()
    }
}

impl HeartbeatClient {
    /// Builds a [`HeartbeatClient`] with the default timeout.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] if the underlying HTTP client cannot be constructed.
    pub fn new(control_url: &str, agent_token: impl Into<String>) -> Result<Self, AgentError> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_HTTP_TIMEOUT)
            .build()?;
        Ok(Self::with_client(http, control_url, agent_token))
    }

    /// Builds a [`HeartbeatClient`] using a caller-supplied [`reqwest::Client`].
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
            agent_token: agent_token.into(),
        }
    }

    /// Sends a single [`AgentHeartbeat`] via `POST /api/v1/agents/heartbeat` with Bearer auth
    /// and parses the returned [`HeartbeatAck`] containing zero or more claimed jobs.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] on transport failure, [`AgentError::ControlPlaneRejected`]
    /// on non-2xx HTTP status, or [`AgentError::InvalidResponse`] on malformed JSON.
    pub async fn send_heartbeat(
        &self,
        heartbeat: &AgentHeartbeat,
    ) -> Result<HeartbeatAck, AgentError> {
        let response = self
            .http
            .post(&self.heartbeat_url)
            .bearer_auth(&self.agent_token)
            .json(heartbeat)
            .send()
            .await?;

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
    /// Retries transient transport/5xx/429 errors a bounded number of times; 4xx validation
    /// errors fail immediately without retry.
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

        let mut retry_idx = 0;
        loop {
            let attempt_outcome = self.post_job_result_once(&url, result).await;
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
        result: &JobResultRequest,
    ) -> Result<(), AgentError> {
        let response = self
            .http
            .post(url)
            .bearer_auth(&self.agent_token)
            .json(result)
            .send()
            .await?;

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
