//! Lifecycle job inspection (`GET /api/v1/jobs/{id}`) and agent result reporting
//! (`POST /api/v1/agents/jobs/{job_id}/result`) routes.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use backplane_domain::{ApiErrorBody, JobResultRequest, JobSummary};
use chrono::Utc;

use crate::AppState;
use crate::error::ApiError;

/// Returns the current status, attempts, error, and result payload of a lifecycle job.
#[utoipa::path(
    get,
    path = "/api/v1/jobs/{id}",
    tag = "jobs",
    operation_id = "getJob",
    security(("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Lifecycle job identifier")
    ),
    responses(
        (status = 200, description = "Job status and execution metadata", body = JobSummary),
        (status = 401, description = "Missing or invalid Basic credentials", body = ApiErrorBody),
        (status = 404, description = "Job not found", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn get_job(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<JobSummary>, ApiError> {
    let job = state
        .store
        .get_job(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("job '{id}' was not found")))?;
    Ok(Json(job))
}

/// Records the terminal execution result of a `running` job reported by a node agent.
#[utoipa::path(
    post,
    path = "/api/v1/agents/jobs/{job_id}/result",
    tag = "agents",
    operation_id = "postAgentJobResult",
    security(("bearerAuth" = [])),
    params(
        ("job_id" = String, Path, description = "Claimed job identifier")
    ),
    request_body = JobResultRequest,
    responses(
        (status = 200, description = "Job result recorded", body = JobSummary),
        (status = 400, description = "Invalid job result payload", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid Bearer token", body = ApiErrorBody),
        (status = 404, description = "Job not found", body = ApiErrorBody),
        (status = 409, description = "Job belongs to another node or is not running", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_job_result(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    payload: Result<Json<JobResultRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<JobSummary>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let updated = state
        .store
        .complete_job(&job_id, &request, Utc::now())
        .await?;

    tracing::info!(
        job_id = %updated.id,
        node_id = %updated.node_id,
        status = %updated.status,
        "recorded agent job result"
    );

    Ok((StatusCode::OK, Json(updated)))
}
