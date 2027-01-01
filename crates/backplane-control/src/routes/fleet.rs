//! Read-only fleet inventory route (`GET /api/v1/fleet`).

use axum::Json;
use axum::extract::State;
use backplane_domain::{ApiErrorBody, FleetSnapshot};
use chrono::Utc;

use crate::AppState;
use crate::error::ApiError;

/// Returns the current read-only fleet snapshot including nodes, platform capabilities, and instances.
#[utoipa::path(
    get,
    path = "/api/v1/fleet",
    tag = "fleet",
    operation_id = "getFleet",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    responses(
        (status = 200, description = "Current fleet snapshot", body = FleetSnapshot),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn get_fleet(State(state): State<AppState>) -> Result<Json<FleetSnapshot>, ApiError> {
    let snapshot = state
        .store
        .fleet_snapshot(Utc::now(), state.stale_after)
        .await?;
    Ok(Json(snapshot))
}
