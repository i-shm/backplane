//! Managed instance creation and lifecycle action routes (`POST /api/v1/instances*`).

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use backplane_domain::{
    ApiErrorBody, CreateInstanceRequest, CreateInstanceResponse, InstanceActionRequest,
    InstanceActionResponse, RemoveInstanceRequest, RemoveInstanceResponse,
};
use chrono::Utc;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiError;

const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;

/// Enqueues creation of a new Backplane-managed Hermes instance.
///
/// Clients may supply an `Idempotency-Key` HTTP header; if omitted or empty, the control plane
/// derives a deterministic fallback key `create:<node_id>:<name>`. Replaying the same key returns
/// the existing instance and job without creating duplicates.
#[utoipa::path(
    post,
    path = "/api/v1/instances",
    tag = "instances",
    operation_id = "postInstance",
    security(("basicAuth" = [])),
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key (defaults to create:<node_id>:<name>)")
    ),
    request_body = CreateInstanceRequest,
    responses(
        (status = 201, description = "Managed instance create job enqueued (or existing job returned on replay)", body = CreateInstanceResponse),
        (status = 400, description = "Invalid instance specification or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid Basic credentials", body = ApiErrorBody),
        (status = 404, description = "Target node not found", body = ApiErrorBody),
        (status = 409, description = "Duplicate instance name or idempotency conflict", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<CreateInstanceRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CreateInstanceResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let idempotency_key = match extract_idempotency_key(&headers)? {
        Some(key) => key,
        None => format!("create:{}:{}", request.node_id, request.name.trim()),
    };

    let response = state
        .store
        .enqueue_create_instance(request, &idempotency_key, Utc::now())
        .await?;

    tracing::info!(
        instance_id = %response.instance.id,
        node_id = %response.instance.node_id,
        job_id = %response.job.id,
        "enqueued managed instance creation"
    );

    Ok((StatusCode::CREATED, Json(response)))
}

/// Enqueues a lifecycle action (`start`, `stop`, `restart`, or `delete`) for a Backplane-managed
/// instance.
///
/// Unmanaged discovered containers are rejected with `409 Conflict` (`instance_unmanaged`).
/// Clients may supply an `Idempotency-Key` header for safe retries; if omitted, a unique key is
/// generated per request while still enforcing at most one active job per instance.
#[utoipa::path(
    post,
    path = "/api/v1/instances/{id}/actions",
    tag = "instances",
    operation_id = "postInstanceAction",
    security(("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)"),
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key for safe retries")
    ),
    request_body = InstanceActionRequest,
    responses(
        (status = 202, description = "Lifecycle action job enqueued (or existing job returned on replay)", body = InstanceActionResponse),
        (status = 400, description = "Invalid action payload or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid Basic credentials", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged, busy, or idempotency key conflicted", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance_action(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    payload: Result<Json<InstanceActionRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<InstanceActionResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let idempotency_key = match extract_idempotency_key(&headers)? {
        Some(key) => key,
        None => format!("action:{id}:{}:{}", request.action.as_str(), Uuid::new_v4()),
    };

    let job = state
        .store
        .enqueue_instance_action(&id, request.action, &idempotency_key, Utc::now())
        .await?;

    tracing::info!(
        instance_id = %id,
        action = %request.action,
        job_id = %job.id,
        "enqueued managed instance action"
    );

    Ok((StatusCode::ACCEPTED, Json(InstanceActionResponse { job })))
}

/// Enqueues a removal, archive, or data export job (`delete`, `archive`, or `export`) for a
/// Backplane-managed instance.
///
/// - `delete`: removes the managed container (and deletes its host data directory when
///   `delete_data` is `true`).
/// - `archive`: packages all regular files in the instance data directory into a ZIP artifact,
///   removes the managed container, marks the instance deleted on success, and deletes the host
///   data directory when `delete_data` is `true`.
/// - `export`: packages all regular files in the instance data directory into a ZIP artifact while
///   leaving the container running and instance state unchanged.
///
/// Security warning: `archive` and `export` ZIP artifacts contain all regular files in the
/// instance data directory, including any secrets or credentials stored there.
///
/// Unmanaged discovered containers are rejected with `409 Conflict` (`instance_unmanaged`).
#[utoipa::path(
    post,
    path = "/api/v1/instances/{id}/remove",
    tag = "instances",
    operation_id = "postInstanceRemove",
    security(("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)"),
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key for safe retries")
    ),
    request_body = RemoveInstanceRequest,
    responses(
        (status = 202, description = "Removal, archive, or export job enqueued (or existing job returned on replay)", body = RemoveInstanceResponse),
        (status = 400, description = "Invalid remove payload or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid Basic credentials", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged, busy, or idempotency key conflicted", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance_remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    payload: Result<Json<RemoveInstanceRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<RemoveInstanceResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let idempotency_key = match extract_idempotency_key(&headers)? {
        Some(key) => key,
        None => format!("remove:{id}:{}:{}", request.mode.as_str(), Uuid::new_v4()),
    };

    let job = state
        .store
        .enqueue_instance_remove(&id, request, &idempotency_key, Utc::now())
        .await?;

    tracing::info!(
        instance_id = %id,
        mode = %request.mode,
        delete_data = request.delete_data,
        job_id = %job.id,
        "enqueued managed instance remove/archive/export job"
    );

    Ok((StatusCode::ACCEPTED, Json(RemoveInstanceResponse { job })))
}

fn extract_idempotency_key(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(raw_header) = headers.get(IDEMPOTENCY_KEY_HEADER) else {
        return Ok(None);
    };
    let value = raw_header.to_str().map_err(|_| {
        ApiError::bad_request(
            "invalid_idempotency_key",
            "Idempotency-Key header must be valid UTF-8",
        )
    })?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_IDEMPOTENCY_KEY_LEN || trimmed.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "invalid_idempotency_key",
            format!(
                "Idempotency-Key must be at most {MAX_IDEMPOTENCY_KEY_LEN} non-control characters"
            ),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}
