//! Node agent heartbeat ingestion route (`POST /api/v1/agents/heartbeat`).

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::{Extension, Json};
use backplane_domain::{AgentHeartbeat, ApiErrorBody, AuditOutcome, HeartbeatAck};
use chrono::Utc;

use crate::AppState;
use crate::auth::AgentAuthContext;
use crate::db::AuditEventInput;
use crate::error::ApiError;

/// Accepts a node agent heartbeat, idempotently upserts node/instance inventory, and atomically
/// claims at most one pending lifecycle job for the reporting node.
///
/// When authenticated via per-node HMAC credentials, `heartbeat.node_id` must match the
/// authenticated credential's bound node UUID; mismatched payloads are rejected with `409 Conflict`
/// and audited.
#[utoipa::path(
    post,
    path = "/api/v1/agents/heartbeat",
    tag = "agents",
    operation_id = "postAgentHeartbeat",
    security(("agentHmac" = []), ("bearerAuth" = [])),
    request_body = AgentHeartbeat,
    responses(
        (status = 202, description = "Heartbeat accepted with zero or one claimed job", body = HeartbeatAck),
        (status = 400, description = "Invalid heartbeat payload", body = ApiErrorBody),
        (status = 401, description = "Missing, expired, revoked, or invalid agent credentials", body = ApiErrorBody),
        (status = 409, description = "Node name conflict, replayed nonce, or authenticated node_id mismatch", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_heartbeat(
    State(state): State<AppState>,
    Extension(agent_auth): Extension<AgentAuthContext>,
    payload: Result<Json<AgentHeartbeat>, JsonRejection>,
) -> Result<(StatusCode, Json<HeartbeatAck>), ApiError> {
    let Json(heartbeat) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let now = Utc::now();

    if let Some(auth_node_id) = agent_auth
        .node_id
        .filter(|&auth_node_id| heartbeat.node_id != auth_node_id)
    {
        state
            .record_audit(AuditEventInput {
                at: now,
                actor: format!("node:{auth_node_id}"),
                role: None,
                action: "agent.auth.failure".to_owned(),
                target: Some("POST /api/v1/agents/heartbeat".to_owned()),
                outcome: AuditOutcome::Denied,
                ip: Some(agent_auth.client_ip),
                details: Some(serde_json::json!({
                    "auth_mode": agent_auth.auth_mode,
                    "credential_id": agent_auth.credential_id,
                    "reason": "heartbeat_node_mismatch",
                    "authenticated_node_id": auth_node_id,
                    "payload_node_id": heartbeat.node_id,
                })),
            })
            .await;
        return Err(ApiError::conflict(
            "node_id_mismatch",
            format!(
                "heartbeat node_id '{}' does not match authenticated node '{auth_node_id}'",
                heartbeat.node_id
            ),
        ));
    }

    if heartbeat.node.name.trim().is_empty() {
        return Err(ApiError::bad_request(
            "invalid_heartbeat",
            "node.name must not be empty",
        ));
    }

    if heartbeat.node.agent_version.trim().is_empty() {
        return Err(ApiError::bad_request(
            "invalid_heartbeat",
            "node.agent_version must not be empty",
        ));
    }

    state.store.upsert_heartbeat(&heartbeat, now).await?;

    let claimed = state
        .store
        .claim_next_job_for_node(heartbeat.node_id, now)
        .await?;
    let jobs = claimed.into_iter().collect::<Vec<_>>();

    tracing::debug!(
        node_id = %heartbeat.node_id,
        node_name = %heartbeat.node.name,
        auth_mode = agent_auth.auth_mode,
        instance_count = heartbeat.instances.len(),
        claimed_jobs = jobs.len(),
        "accepted node heartbeat"
    );

    Ok((StatusCode::ACCEPTED, Json(HeartbeatAck::ok(jobs))))
}
