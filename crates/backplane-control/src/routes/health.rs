//! Public liveness probe route (`GET /healthz`).

use axum::Json;
use backplane_domain::OkResponse;

/// Liveness endpoint returning `{"ok": true}` without authentication.
#[utoipa::path(
    get,
    path = "/healthz",
    tag = "health",
    operation_id = "getHealthz",
    responses(
        (status = 200, description = "Control plane is healthy", body = OkResponse)
    )
)]
pub async fn healthz() -> Json<OkResponse> {
    Json(OkResponse::ok())
}
