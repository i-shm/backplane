//! OpenAPI JSON specification route (`GET /api/v1/openapi.json`).

use axum::http::header;
use axum::response::IntoResponse;
use backplane_domain::ApiErrorBody;

use crate::error::ApiError;

/// Returns the generated OpenAPI 3.1 JSON specification for the control-plane API.
#[utoipa::path(
    get,
    path = "/api/v1/openapi.json",
    tag = "openapi",
    operation_id = "getOpenApi",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    responses(
        (status = 200, description = "OpenAPI 3.1 JSON specification"),
        (status = 401, description = "Missing or invalid credentials", body = ApiErrorBody)
    )
)]
pub async fn get_openapi() -> Result<impl IntoResponse, ApiError> {
    let json = crate::openapi::build_openapi_json()
        .map_err(|err| ApiError::internal(format!("failed to serialize openapi spec: {err}")))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json))
}
