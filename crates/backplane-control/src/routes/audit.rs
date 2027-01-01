//! Owner-only security and mutation audit log query route (`GET /api/v1/audit`).

use std::str::FromStr;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use backplane_domain::{ApiErrorBody, AuditLogResponse, AuditOutcome};
use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::AppState;
use crate::db::AuditFilter;
use crate::error::ApiError;

const DEFAULT_AUDIT_LIMIT: u32 = 50;
const MAX_AUDIT_LIMIT: u32 = 500;

/// Query parameters for `GET /api/v1/audit`.
#[derive(Debug, Default, Deserialize)]
pub struct AuditLogQuery {
    /// Maximum number of audit events to return (`1..=500`, defaults to `50`).
    pub limit: Option<u32>,
    /// Zero-based pagination offset (defaults to `0`).
    pub offset: Option<u64>,
    /// Optional RFC3339 lower-bound timestamp filter (`at >= since`).
    pub since: Option<String>,
    /// Optional exact actor username filter.
    pub actor: Option<String>,
    /// Optional exact action name filter (for example `auth.login`, `instance.create`, `rbac.denied`).
    pub action: Option<String>,
    /// Optional outcome filter (`success`, `failure`, `denied`, `locked_out`).
    pub outcome: Option<String>,
}

/// Returns paginated security and mutation audit events ordered newest-first (`owner` role only).
#[utoipa::path(
    get,
    path = "/api/v1/audit",
    tag = "audit",
    operation_id = "getAuditLog",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("limit" = Option<u32>, Query, description = "Maximum number of events to return (1..=500, default 50)"),
        ("offset" = Option<u64>, Query, description = "Pagination offset (default 0)"),
        ("since" = Option<String>, Query, description = "Optional RFC3339 lower-bound timestamp filter (at >= since)"),
        ("actor" = Option<String>, Query, description = "Optional exact actor username filter"),
        ("action" = Option<String>, Query, description = "Optional exact action name filter"),
        ("outcome" = Option<String>, Query, description = "Optional outcome filter (success, failure, denied, locked_out)")
    ),
    responses(
        (status = 200, description = "Paginated audit events", body = AuditLogResponse),
        (status = 400, description = "Invalid query parameter", body = ApiErrorBody),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 403, description = "Owner role required", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn get_audit(
    State(state): State<AppState>,
    query: Result<Query<AuditLogQuery>, QueryRejection>,
) -> Result<Json<AuditLogResponse>, ApiError> {
    let Query(params) =
        query.map_err(|err| ApiError::bad_request("invalid_query", err.to_string()))?;

    let limit = params.limit.unwrap_or(DEFAULT_AUDIT_LIMIT);
    if limit == 0 || limit > MAX_AUDIT_LIMIT {
        return Err(ApiError::bad_request(
            "invalid_limit",
            format!("limit must be between 1 and {MAX_AUDIT_LIMIT}"),
        ));
    }

    let since = match params
        .since
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let parsed = DateTime::parse_from_rfc3339(raw)
                .map(|dt| dt.with_timezone(&Utc))
                .map_err(|err| {
                    ApiError::bad_request(
                        "invalid_since",
                        format!("invalid RFC3339 timestamp '{raw}': {err}"),
                    )
                })?;
            Some(parsed)
        }
        None => None,
    };

    let outcome = match params
        .outcome
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            let parsed = AuditOutcome::from_str(raw).map_err(|_| {
                ApiError::bad_request(
                    "invalid_outcome",
                    format!(
                        "unsupported outcome '{raw}'; expected success, failure, denied, or locked_out"
                    ),
                )
            })?;
            Some(parsed)
        }
        None => None,
    };

    let filter = AuditFilter {
        limit,
        offset: params.offset.unwrap_or(0),
        since,
        actor: params
            .actor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        action: params
            .action
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        outcome,
    };

    let response = state.store.list_audit_events(&filter).await?;
    Ok(Json(response))
}
