//! Lifecycle job inspection (`GET /api/v1/jobs/{id}`), archive artifact download
//! (`GET /api/v1/jobs/{id}/artifact`), and agent result reporting
//! (`POST /api/v1/agents/jobs/{job_id}/result`) routes.

use std::fs;
use std::io;
use std::path::{Component, Path as StdPath, PathBuf};

use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::{Extension, Json};
use backplane_domain::{
    ApiErrorBody, AuditOutcome, JobKind, JobResultRequest, JobStatus, JobSummary,
};
use chrono::Utc;

use crate::AppState;
use crate::auth::AgentAuthContext;
use crate::db::AuditEventInput;
use crate::error::{ApiError, StoreError};

/// Returns the current status, attempts, error, and result payload of a lifecycle job.
#[utoipa::path(
    get,
    path = "/api/v1/jobs/{id}",
    tag = "jobs",
    operation_id = "getJob",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Lifecycle job identifier")
    ),
    responses(
        (status = 200, description = "Job status and execution metadata", body = JobSummary),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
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

/// Downloads the ZIP archive artifact produced by a succeeded `export_instance` or
/// `archive_instance` job.
///
/// Single-node pilot model: `backplane-control` reads the finalized ZIP directly from the shared
/// `BACKPLANE_ARCHIVE_ROOT` directory after verifying that its canonical path resides strictly
/// beneath the configured archive root. Multi-node artifact upload from remote agents is tracked
/// as future work.
///
/// Security warning: exported ZIP artifacts include all regular files from the instance data
/// directory, which may contain secrets or credentials.
#[utoipa::path(
    get,
    path = "/api/v1/jobs/{id}/artifact",
    tag = "jobs",
    operation_id = "getJobArtifact",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Lifecycle job identifier")
    ),
    responses(
        (status = 200, description = "ZIP archive artifact bytes", body = Vec<u8>, content_type = "application/zip"),
        (status = 400, description = "Job kind does not produce an artifact or artifact path is invalid", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions", body = ApiErrorBody),
        (status = 404, description = "Job or artifact file not found", body = ApiErrorBody),
        (status = 409, description = "Job has not succeeded yet", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn get_job_artifact(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let job = state
        .store
        .get_job(&id)
        .await?
        .ok_or_else(|| ApiError::not_found(format!("job '{id}' was not found")))?;

    if !matches!(job.kind, JobKind::ExportInstance | JobKind::ArchiveInstance) {
        return Err(ApiError::bad_request(
            "invalid_job_kind",
            format!(
                "job '{id}' of kind '{}' does not produce a downloadable archive artifact",
                job.kind
            ),
        ));
    }

    if job.status != JobStatus::Succeeded {
        return Err(ApiError::conflict(
            "job_not_succeeded",
            format!(
                "job '{id}' is in state '{}' and has no completed artifact",
                job.status
            ),
        ));
    }

    let result_obj = job
        .result
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                format!("job '{id}' result does not contain artifact metadata"),
            )
        })?;

    let archive_path_raw = result_obj
        .get("archive_path")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                format!("job '{id}' result does not contain an archive_path"),
            )
        })?
        .to_owned();

    let requested_file_name = result_obj
        .get("file_name")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);

    let archive_root = state.archive_root.clone();
    let (canonical_path, download_name, bytes) =
        tokio::task::spawn_blocking(move || -> Result<(PathBuf, String, Vec<u8>), ApiError> {
            let resolved = resolve_artifact_path(&archive_root, &archive_path_raw)?;
            let fallback_name = resolved
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("archive.zip");
            let safe_name = sanitize_download_filename(
                requested_file_name.as_deref().unwrap_or(fallback_name),
                fallback_name,
            );
            let bytes = fs::read(&resolved).map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => ApiError::new(
                    StatusCode::NOT_FOUND,
                    "artifact_not_found",
                    "archive artifact file was not found on disk",
                ),
                _ => ApiError::internal(format!(
                    "failed to read archive artifact '{}': {err}",
                    resolved.display()
                )),
            })?;
            Ok((resolved, safe_name, bytes))
        })
        .await
        .map_err(|err| ApiError::internal(format!("artifact download task panicked: {err}")))??;

    tracing::info!(
        job_id = %id,
        kind = %job.kind,
        archive_path = %canonical_path.display(),
        bytes = bytes.len(),
        "serving job archive artifact"
    );

    let content_len = bytes.len();
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    let disposition = format!("attachment; filename=\"{download_name}\"");
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    if let Ok(value) = HeaderValue::from_str(&content_len.to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }

    Ok(response)
}

/// Validates that `archive_path_raw` resolves to a regular, non-symlink file strictly inside
/// `archive_root`.
pub(crate) fn resolve_artifact_path(
    archive_root: &StdPath,
    archive_path_raw: &str,
) -> Result<PathBuf, ApiError> {
    if archive_path_raw.is_empty() || archive_path_raw.contains('\0') {
        return Err(ApiError::bad_request(
            "invalid_artifact_path",
            "archive_path must be non-empty and contain no NUL bytes",
        ));
    }

    let candidate = StdPath::new(archive_path_raw);
    if !candidate.is_absolute()
        || candidate
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(ApiError::bad_request(
            "invalid_artifact_path",
            "archive_path must be an absolute path without '..' traversal",
        ));
    }

    let canonical_root = match fs::canonicalize(archive_root) {
        Ok(root) => root,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                "configured archive root directory does not exist",
            ));
        }
        Err(err) => {
            return Err(ApiError::internal(format!(
                "failed to canonicalize archive root '{}': {err}",
                archive_root.display()
            )));
        }
    };

    let meta = match fs::symlink_metadata(candidate) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                "archive artifact file was not found",
            ));
        }
        Err(err) => {
            return Err(ApiError::internal(format!(
                "failed to inspect archive artifact '{}': {err}",
                candidate.display()
            )));
        }
    };

    if meta.file_type().is_symlink() {
        return Err(ApiError::bad_request(
            "invalid_artifact_path",
            "archive artifact path must not be a symlink",
        ));
    }
    if !meta.is_file() {
        return Err(ApiError::bad_request(
            "invalid_artifact_path",
            "archive artifact path must be a regular file",
        ));
    }

    let canonical_file = match fs::canonicalize(candidate) {
        Ok(path) => path,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                "archive artifact file was not found",
            ));
        }
        Err(err) => {
            return Err(ApiError::internal(format!(
                "failed to canonicalize archive artifact '{}': {err}",
                candidate.display()
            )));
        }
    };

    if !canonical_file.starts_with(&canonical_root) || canonical_file == canonical_root {
        return Err(ApiError::bad_request(
            "invalid_artifact_path",
            "archive artifact path escapes configured archive root",
        ));
    }

    Ok(canonical_file)
}

pub(crate) fn sanitize_download_filename(primary: &str, fallback: &str) -> String {
    for candidate in [primary, fallback] {
        let trimmed = candidate.trim();
        let is_safe = !trimmed.is_empty()
            && !trimmed.starts_with('.')
            && !trimmed.contains("..")
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
        if is_safe {
            if trimmed.ends_with(".zip") {
                return trimmed.to_owned();
            }
            return format!("{trimmed}.zip");
        }
    }
    "archive.zip".to_owned()
}

/// Records the terminal execution result of a `running` job reported by a node agent.
///
/// When authenticated via per-node HMAC credentials, both `request.node_id` and the target job's
/// owning node must match the authenticated node UUID; cross-node submissions are rejected with
/// `409 Conflict` and audited.
#[utoipa::path(
    post,
    path = "/api/v1/agents/jobs/{job_id}/result",
    tag = "agents",
    operation_id = "postAgentJobResult",
    security(("agentHmac" = []), ("bearerAuth" = [])),
    params(
        ("job_id" = String, Path, description = "Claimed job identifier")
    ),
    request_body = JobResultRequest,
    responses(
        (status = 200, description = "Job result recorded", body = JobSummary),
        (status = 400, description = "Invalid job result payload", body = ApiErrorBody),
        (status = 401, description = "Missing, expired, revoked, or invalid agent credentials", body = ApiErrorBody),
        (status = 404, description = "Job not found", body = ApiErrorBody),
        (status = 409, description = "Job belongs to another node, nonce replayed, authenticated node_id mismatch, or job is not running", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_job_result(
    State(state): State<AppState>,
    Extension(agent_auth): Extension<AgentAuthContext>,
    Path(job_id): Path<String>,
    payload: Result<Json<JobResultRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<JobSummary>), ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let now = Utc::now();

    if let Some(auth_node_id) = agent_auth
        .node_id
        .filter(|&auth_node_id| request.node_id != auth_node_id)
    {
        state
            .record_audit(AuditEventInput {
                at: now,
                actor: format!("node:{auth_node_id}"),
                role: None,
                action: "agent.auth.failure".to_owned(),
                target: Some(format!("POST /api/v1/agents/jobs/{job_id}/result")),
                outcome: AuditOutcome::Denied,
                ip: Some(agent_auth.client_ip),
                details: Some(serde_json::json!({
                    "auth_mode": agent_auth.auth_mode,
                    "credential_id": agent_auth.credential_id,
                    "reason": "job_result_node_mismatch",
                    "job_id": job_id,
                    "authenticated_node_id": auth_node_id,
                    "payload_node_id": request.node_id,
                })),
            })
            .await;
        return Err(ApiError::conflict(
            "node_id_mismatch",
            format!(
                "job result node_id '{}' does not match authenticated node '{auth_node_id}'",
                request.node_id
            ),
        ));
    }

    let updated = match state.store.complete_job(&job_id, &request, now).await {
        Ok(summary) => summary,
        Err(
            err @ StoreError::JobNodeMismatch {
                expected_node_id,
                actual_node_id,
                ..
            },
        ) => {
            let actor = agent_auth
                .node_id
                .map(|id| format!("node:{id}"))
                .unwrap_or_else(|| format!("node:{actual_node_id}"));
            state
                .record_audit(AuditEventInput {
                    at: now,
                    actor,
                    role: None,
                    action: "agent.auth.failure".to_owned(),
                    target: Some(format!("POST /api/v1/agents/jobs/{job_id}/result")),
                    outcome: AuditOutcome::Denied,
                    ip: Some(agent_auth.client_ip),
                    details: Some(serde_json::json!({
                        "auth_mode": agent_auth.auth_mode,
                        "credential_id": agent_auth.credential_id,
                        "reason": "job_assigned_to_other_node",
                        "job_id": job_id,
                        "expected_node_id": expected_node_id,
                        "actual_node_id": actual_node_id,
                    })),
                })
                .await;
            return Err(ApiError::from(err));
        }
        Err(err) => return Err(ApiError::from(err)),
    };

    tracing::info!(
        job_id = %updated.id,
        node_id = %updated.node_id,
        auth_mode = agent_auth.auth_mode,
        status = %updated.status,
        "recorded agent job result"
    );

    Ok((StatusCode::OK, Json(updated)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_artifact_path_allows_valid_file_and_rejects_escapes() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let archive_root = temp.path().join("archives");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&archive_root).expect("create archive root");
        fs::create_dir_all(&outside).expect("create outside dir");

        let valid_zip = archive_root.join("hermes-a-20261229T120000Z-12345678.zip");
        let outside_file = outside.join("secret.zip");
        fs::write(&valid_zip, b"PK\x05\x06").expect("write valid zip");
        fs::write(&outside_file, b"secret").expect("write outside file");

        let resolved = resolve_artifact_path(&archive_root, valid_zip.to_str().expect("utf8 path"))
            .expect("valid archive under root resolves");
        assert_eq!(
            resolved,
            fs::canonicalize(&valid_zip).expect("canonical valid zip")
        );

        assert!(resolve_artifact_path(&archive_root, "").is_err());
        assert!(resolve_artifact_path(&archive_root, "relative.zip").is_err());
        assert!(
            resolve_artifact_path(
                &archive_root,
                archive_root
                    .join("../outside/secret.zip")
                    .to_str()
                    .expect("utf8 path")
            )
            .is_err()
        );
        assert!(
            resolve_artifact_path(&archive_root, outside_file.to_str().expect("utf8 path"))
                .is_err()
        );
        assert!(
            resolve_artifact_path(&archive_root, archive_root.to_str().expect("utf8 path"))
                .is_err()
        );
        assert!(
            resolve_artifact_path(
                &archive_root,
                archive_root
                    .join("missing.zip")
                    .to_str()
                    .expect("utf8 path")
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_artifact_path_rejects_symlink_inside_archive_root() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().expect("create tempdir");
        let archive_root = temp.path().join("archives");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&archive_root).expect("create archive root");
        fs::create_dir_all(&outside).expect("create outside dir");

        let secret = outside.join("secret.txt");
        fs::write(&secret, b"top-secret").expect("write secret");
        let link = archive_root.join("escape.zip");
        symlink(&secret, &link).expect("create symlink");

        assert!(
            resolve_artifact_path(&archive_root, link.to_str().expect("utf8 path")).is_err(),
            "symlink artifact must be rejected"
        );
    }

    #[test]
    fn sanitize_download_filename_prevents_header_and_path_injection() {
        assert_eq!(
            sanitize_download_filename("hermes-a-20261229T120000Z-abcd1234.zip", "fallback.zip"),
            "hermes-a-20261229T120000Z-abcd1234.zip"
        );
        assert_eq!(
            sanitize_download_filename("../evil.zip", "safe.zip"),
            "safe.zip"
        );
        assert_eq!(
            sanitize_download_filename("bad\"\r\nname.zip", "also/bad"),
            "archive.zip"
        );
    }
}
