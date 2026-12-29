//! HTTP client delivering authenticated heartbeats to `backplane-control`.

use std::fmt;
use std::time::Duration;

use backplane_domain::AgentHeartbeat;

use crate::error::AgentError;

const DEFAULT_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ERROR_BODY_LEN: usize = 512;

/// HTTP client configured to post [`AgentHeartbeat`] payloads to the control plane.
#[derive(Clone)]
pub struct HeartbeatClient {
    http: reqwest::Client,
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
        let base = control_url.trim().trim_end_matches('/');
        Self {
            http,
            heartbeat_url: format!("{base}/api/v1/agents/heartbeat"),
            agent_token: agent_token.into(),
        }
    }

    /// Sends a single [`AgentHeartbeat`] via `POST /api/v1/agents/heartbeat` with Bearer auth.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] on transport failure or [`AgentError::ControlPlaneRejected`]
    /// if the control plane responds with a non-2xx HTTP status.
    pub async fn send_heartbeat(&self, heartbeat: &AgentHeartbeat) -> Result<(), AgentError> {
        let response = self
            .http
            .post(&self.heartbeat_url)
            .bearer_auth(&self.agent_token)
            .json(heartbeat)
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
