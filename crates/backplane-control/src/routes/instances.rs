//! Managed instance creation and lifecycle action routes (`POST /api/v1/instances*`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use backplane_domain::{
    ApiErrorBody, ApplyInstanceResourcesResponse, AuditOutcome, CreateInstanceRequest,
    CreateInstanceResponse, InstanceActionRequest, InstanceActionResponse, RemoveInstanceRequest,
    RemoveInstanceResponse, UpdateInstanceRequest, UpdateInstanceResourcesRequest,
    UpdateInstanceResourcesResponse, UpdateInstanceResponse,
};
use chrono::Utc;
use uuid::Uuid;

use crate::AppState;
use crate::auth::AuthContext;
use crate::db::AuditEventInput;
use crate::error::ApiError;

const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";
const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;

/// Enqueues creation of a new Backplane-managed Hermes instance.
///
/// New instances default to the `desktop` profile when `profile` is omitted (`headless` remains
/// selectable explicitly). When `provision_webapp` is enabled (the default), the control plane
/// generates a strong random webapp password, dispatches webapp setup inside the `create_instance`
/// job, and returns the credentials **once** in `response.webapp`. Credentials are never stored
/// in job results or logs, and `response.webapp` is omitted on idempotent replays or when
/// `provision_webapp` is `false`.
///
/// Clients may supply an `Idempotency-Key` HTTP header; if omitted or empty, the control plane
/// derives a deterministic fallback key `create:<node_id>:<name>`. Replaying the same key returns
/// the existing instance and job without creating duplicates.
#[utoipa::path(
    post,
    path = "/api/v1/instances",
    tag = "instances",
    operation_id = "postInstance",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key (defaults to create:<node_id>:<name>)")
    ),
    request_body = CreateInstanceRequest,
    responses(
        (status = 201, description = "Managed instance create job enqueued (one-time webapp credentials included only on initial creation when enabled)", body = CreateInstanceResponse),
        (status = 400, description = "Invalid instance specification or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Target node not found", body = ApiErrorBody),
        (status = 409, description = "Duplicate instance name or idempotency conflict", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    headers: HeaderMap,
    payload: Result<Json<CreateInstanceRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CreateInstanceResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let idempotency_key = match extract_idempotency_key(&headers)? {
        Some(key) => key,
        None => format!("create:{}:{}", request.node_id, request.name.trim()),
    };

    let target_hint = format!("{}:{}", request.node_id, request.name.trim());
    let profile = request.profile;
    let node_id = request.node_id;
    let name = request.name.clone();
    let now = Utc::now();

    match state
        .store
        .enqueue_create_instance(request, &idempotency_key, now)
        .await
    {
        Ok(response) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.create".to_owned(),
                    target: Some(response.instance.id.0.clone()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": response.instance.node_id,
                        "name": response.instance.name,
                        "profile": response.instance.profile.as_str(),
                        "job_id": response.job.id,
                    })),
                })
                .await;

            tracing::info!(
                instance_id = %response.instance.id,
                node_id = %response.instance.node_id,
                job_id = %response.job.id,
                "enqueued managed instance creation"
            );

            Ok((StatusCode::CREATED, Json(response)))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.create".to_owned(),
                    target: Some(target_hint),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "node_id": node_id,
                        "name": name,
                        "profile": profile.as_str(),
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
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
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)"),
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key for safe retries")
    ),
    request_body = InstanceActionRequest,
    responses(
        (status = 202, description = "Lifecycle action job enqueued (or existing job returned on replay)", body = InstanceActionResponse),
        (status = 400, description = "Invalid action payload or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged, busy, or idempotency key conflicted", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance_action(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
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

    let now = Utc::now();
    let audit_action = format!("instance.{}", request.action.as_str());

    match state
        .store
        .enqueue_instance_action(&id, request.action, &idempotency_key, now)
        .await
    {
        Ok(job) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: audit_action,
                    target: Some(id.clone()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "action": request.action.as_str(),
                        "job_id": job.id,
                    })),
                })
                .await;

            tracing::info!(
                instance_id = %id,
                action = %request.action,
                job_id = %job.id,
                "enqueued managed instance action"
            );

            Ok((StatusCode::ACCEPTED, Json(InstanceActionResponse { job })))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: audit_action,
                    target: Some(id),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "action": request.action.as_str(),
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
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
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)"),
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key for safe retries")
    ),
    request_body = RemoveInstanceRequest,
    responses(
        (status = 202, description = "Removal, archive, or export job enqueued (or existing job returned on replay)", body = RemoveInstanceResponse),
        (status = 400, description = "Invalid remove payload or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged, busy, or idempotency key conflicted", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance_remove(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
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

    let now = Utc::now();
    let mode = request.mode;
    let delete_data = request.delete_data;
    let audit_action = format!("instance.{}", mode.as_str());

    match state
        .store
        .enqueue_instance_remove(&id, request, &idempotency_key, now)
        .await
    {
        Ok(job) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: audit_action,
                    target: Some(id.clone()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "mode": mode.as_str(),
                        "delete_data": delete_data,
                        "job_id": job.id,
                    })),
                })
                .await;

            tracing::info!(
                instance_id = %id,
                mode = %mode,
                delete_data = delete_data,
                job_id = %job.id,
                "enqueued managed instance remove/archive/export job"
            );

            Ok((StatusCode::ACCEPTED, Json(RemoveInstanceResponse { job })))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: audit_action,
                    target: Some(id),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "mode": mode.as_str(),
                        "delete_data": delete_data,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
}

/// Enqueues an image update job (`update_instance`) for a Backplane-managed instance.
///
/// The control plane validates the target image reference and enqueues a durable job containing
/// both the previous and target [`backplane_domain::InstanceSpec`]. The agent stops and renames
/// the existing container as a rollback backup, recreates the container with the target image and
/// latest stored resource limits while preserving its data volume, and verifies readiness before
/// deleting the backup (rolling back automatically on failure). The stored instance spec and
/// revision are updated only after the job reports `succeeded`.
///
/// Unmanaged discovered containers are rejected with `409 Conflict` (`instance_unmanaged`).
#[utoipa::path(
    post,
    path = "/api/v1/instances/{id}/update",
    tag = "instances",
    operation_id = "postInstanceUpdate",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)"),
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key for safe retries")
    ),
    request_body = UpdateInstanceRequest,
    responses(
        (status = 202, description = "Image update job enqueued (or existing job returned on replay)", body = UpdateInstanceResponse),
        (status = 400, description = "Invalid image reference or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged, busy, or idempotency key conflicted", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance_update(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
    headers: HeaderMap,
    payload: Result<Json<UpdateInstanceRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<UpdateInstanceResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let idempotency_key = match extract_idempotency_key(&headers)? {
        Some(key) => key,
        None => format!("update:{id}:{}", Uuid::new_v4()),
    };

    let now = Utc::now();
    let image = request.image.clone();

    match state
        .store
        .enqueue_instance_update(&id, request, &idempotency_key, now)
        .await
    {
        Ok(job) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.update".to_owned(),
                    target: Some(id.clone()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "image": image,
                        "job_id": job.id,
                    })),
                })
                .await;

            tracing::info!(
                instance_id = %id,
                job_id = %job.id,
                "enqueued managed instance image update job"
            );

            Ok((StatusCode::ACCEPTED, Json(UpdateInstanceResponse { job })))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.update".to_owned(),
                    target: Some(id),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "image": image,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
}

/// Validates and persists updated resource limits on a Backplane-managed instance specification
/// (spec-only; does not touch the running container).
///
/// Omitted fields preserve their current stored values. Persisted container limits (`memory_bytes`,
/// `cpus`, `shm_bytes`, `pids_limit`) are recorded in a new spec revision and applied on the next
/// container recreate (for example `POST /api/v1/instances/{id}/update`). To apply CPU, memory,
/// and PID limits live without recreating the container, use
/// `POST /api/v1/instances/{id}/resources/apply`. `disk_bytes` is stored as advisory metadata only
/// because rootless Podman cannot enforce per-volume disk quotas without host filesystem quota
/// support.
///
/// Rejects unmanaged discovered containers (`409 Conflict`) and instances with an active job
/// (`409 Conflict`).
#[utoipa::path(
    patch,
    path = "/api/v1/instances/{id}/resources",
    tag = "instances",
    operation_id = "patchInstanceResources",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)")
    ),
    request_body = UpdateInstanceResourcesRequest,
    responses(
        (status = 200, description = "Updated resource limits persisted to a new spec revision (applies on next recreate)", body = UpdateInstanceResourcesResponse),
        (status = 400, description = "Invalid or empty resource update payload", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged or has an active job in progress", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn patch_instance_resources(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
    payload: Result<Json<UpdateInstanceResourcesRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<UpdateInstanceResourcesResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let now = Utc::now();
    let requested_details = serde_json::json!({
        "memory_bytes": request.memory_bytes,
        "cpus": request.cpus,
        "shm_bytes": request.shm_bytes,
        "pids_limit": request.pids_limit,
        "disk_bytes": request.disk_bytes,
    });

    match state
        .store
        .update_instance_resources(&id, request, now, state.stale_after)
        .await
    {
        Ok(response) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.resources.update".to_owned(),
                    target: Some(id.clone()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "revision": response.instance.revision,
                        "requested": requested_details,
                    })),
                })
                .await;

            tracing::info!(
                instance_id = %id,
                revision = response.instance.revision,
                "updated managed instance resource limits (applies on next recreate)"
            );

            Ok((StatusCode::OK, Json(response)))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.resources.update".to_owned(),
                    target: Some(id),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "requested": requested_details,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
}

/// Enqueues a durable `update_resources` job to apply CPU, memory, and PID resource limits live
/// to a Backplane-managed container via the Podman container update API.
///
/// The stored spec revision is incremented only after the node agent reports the live update
/// succeeded. Changing `shm_bytes` live is not supported by Podman and fails explicitly with an
/// error requiring container recreate (`PATCH /api/v1/instances/{id}/resources` followed by
/// `POST /api/v1/instances/{id}/update`). `disk_bytes` remains advisory metadata only.
///
/// Rejects unmanaged discovered containers (`409 Conflict`) and instances with an active job
/// (`409 Conflict`).
#[utoipa::path(
    post,
    path = "/api/v1/instances/{id}/resources/apply",
    tag = "instances",
    operation_id = "postInstanceResourcesApply",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Deterministic instance identifier (<node_id>:<name>)"),
        ("Idempotency-Key" = Option<String>, Header, description = "Optional client idempotency key for safe retries")
    ),
    request_body = UpdateInstanceResourcesRequest,
    responses(
        (status = 202, description = "Live resource update job enqueued (or existing job returned on replay)", body = ApplyInstanceResourcesResponse),
        (status = 400, description = "Invalid or empty resource update payload or header", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Instance not found", body = ApiErrorBody),
        (status = 409, description = "Instance is unmanaged, busy, or idempotency key conflicted", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_instance_resources_apply(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
    headers: HeaderMap,
    payload: Result<Json<UpdateInstanceResourcesRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<ApplyInstanceResourcesResponse>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let idempotency_key = match extract_idempotency_key(&headers)? {
        Some(key) => key,
        None => format!("resources-apply:{id}:{}", Uuid::new_v4()),
    };

    let now = Utc::now();
    let requested_details = serde_json::json!({
        "memory_bytes": request.memory_bytes,
        "cpus": request.cpus,
        "shm_bytes": request.shm_bytes,
        "pids_limit": request.pids_limit,
        "disk_bytes": request.disk_bytes,
    });

    match state
        .store
        .enqueue_apply_instance_resources(&id, request, &idempotency_key, now)
        .await
    {
        Ok(job) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.resources.apply".to_owned(),
                    target: Some(id.clone()),
                    outcome: AuditOutcome::Success,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "job_id": job.id,
                        "requested": requested_details,
                    })),
                })
                .await;

            tracing::info!(
                instance_id = %id,
                job_id = %job.id,
                "enqueued managed instance live resource update job"
            );

            Ok((
                StatusCode::ACCEPTED,
                Json(ApplyInstanceResourcesResponse { job }),
            ))
        }
        Err(err) => {
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor: auth.user,
                    role: Some(auth.role),
                    action: "instance.resources.apply".to_owned(),
                    target: Some(id),
                    outcome: AuditOutcome::Failure,
                    ip: Some(auth.client_ip),
                    details: Some(serde_json::json!({
                        "requested": requested_details,
                        "error": err.to_string(),
                    })),
                })
                .await;
            Err(ApiError::from(err))
        }
    }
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
