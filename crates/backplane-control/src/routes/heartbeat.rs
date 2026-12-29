//! Node agent heartbeat ingestion route (`POST /api/v1/agents/heartbeat`).

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use backplane_domain::{AgentHeartbeat, ApiErrorBody, OkResponse};
use chrono::Utc;

use crate::AppState;
use crate::error::ApiError;

/// Accepts a node agent heartbeat and idempotently upserts node and instance inventory.
#[utoipa::path(
    post,
    path = "/api/v1/agents/heartbeat",
    tag = "agents",
    operation_id = "postAgentHeartbeat",
    security(("bearerAuth" = [])),
    request_body = AgentHeartbeat,
    responses(
        (status = 202, description = "Heartbeat accepted", body = OkResponse),
        (status = 400, description = "Invalid heartbeat payload", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid Bearer token", body = ApiErrorBody),
        (status = 409, description = "Node name conflict", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_heartbeat(
    State(state): State<AppState>,
    payload: Result<Json<AgentHeartbeat>, JsonRejection>,
) -> Result<(StatusCode, Json<OkResponse>), ApiError> {
    let Json(heartbeat) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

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

    let now = Utc::now();
    state.store.upsert_heartbeat(&heartbeat, now).await?;

    tracing::debug!(
        node_id = %heartbeat.node_id,
        node_name = %heartbeat.node.name,
        instance_count = heartbeat.instances.len(),
        "accepted node heartbeat"
    );

    Ok((StatusCode::ACCEPTED, Json(OkResponse::ok())))
}
