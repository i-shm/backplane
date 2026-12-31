//! OpenAPI 3.1 document assembly for `backplane-control`.

use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::AppState;

/// Base OpenAPI metadata for the Backplane control plane.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Backplane Control Plane API",
        version = "0.3.0",
        description = "Fleet inventory, runtime metadata, managed instance profiles, lifecycle actions, image updates, resource limits, durable jobs, and node agent heartbeat API."
    ),
    tags(
        (name = "health", description = "Liveness probe"),
        (name = "fleet", description = "Fleet inventory"),
        (name = "nodes", description = "Node hardware inventory and host metrics history"),
        (name = "instances", description = "Managed instance creation and lifecycle actions"),
        (name = "jobs", description = "Durable lifecycle job status"),
        (name = "agents", description = "Node agent heartbeat ingestion and job reporting"),
        (name = "openapi", description = "OpenAPI specification")
    )
)]
pub struct ApiDoc;

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "basicAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Basic)
                    .description(Some(
                        "HTTP Basic authentication for console and admin API routes",
                    ))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "bearerAuth",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "HTTP Bearer token authentication for node agent heartbeats and job results",
                    ))
                    .build(),
            ),
        );
    }
}

/// Builds the complete OpenAPI document covering all control-plane routes, schemas, and security schemes.
#[must_use]
pub fn build_openapi() -> utoipa::openapi::OpenApi {
    let (_, mut openapi) = OpenApiRouter::<AppState>::with_openapi(ApiDoc::openapi())
        .routes(routes!(crate::routes::health::healthz))
        .routes(routes!(crate::routes::heartbeat::post_heartbeat))
        .routes(routes!(crate::routes::jobs::post_job_result))
        .routes(routes!(crate::routes::fleet::get_fleet))
        .routes(routes!(crate::routes::nodes::get_node_metrics))
        .routes(routes!(crate::routes::instances::post_instance))
        .routes(routes!(crate::routes::instances::post_instance_action))
        .routes(routes!(crate::routes::instances::post_instance_remove))
        .routes(routes!(crate::routes::instances::post_instance_update))
        .routes(routes!(crate::routes::instances::patch_instance_resources))
        .routes(routes!(
            crate::routes::instances::post_instance_resources_apply
        ))
        .routes(routes!(crate::routes::jobs::get_job))
        .routes(routes!(crate::routes::jobs::get_job_artifact))
        .routes(routes!(crate::routes::openapi::get_openapi))
        .split_for_parts();

    SecurityAddon.modify(&mut openapi);
    openapi
}

/// Serializes [`build_openapi`] as deterministic pretty-printed JSON with a trailing newline.
///
/// # Errors
/// Returns [`serde_json::Error`] if serialization fails.
pub fn build_openapi_json() -> Result<String, serde_json::Error> {
    let spec = build_openapi();
    let mut rendered = serde_json::to_string_pretty(&spec)?;
    rendered.push('\n');
    Ok(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_export_is_deterministic_and_contains_all_routes() {
        let first = build_openapi_json().expect("first OpenAPI JSON render");
        let second = build_openapi_json().expect("second OpenAPI JSON render");
        assert_eq!(first, second, "OpenAPI JSON output must be deterministic");

        let parsed: serde_json::Value =
            serde_json::from_str(&first).expect("valid OpenAPI JSON document");
        let paths = parsed["paths"].as_object().expect("paths object");
        assert!(paths.contains_key("/healthz"));
        assert!(paths.contains_key("/api/v1/fleet"));
        assert!(paths.contains_key("/api/v1/nodes/{id}/metrics"));
        assert!(paths.contains_key("/api/v1/instances"));
        assert!(paths.contains_key("/api/v1/instances/{id}/actions"));
        assert!(paths.contains_key("/api/v1/instances/{id}/remove"));
        assert!(paths.contains_key("/api/v1/instances/{id}/update"));
        assert!(paths.contains_key("/api/v1/instances/{id}/resources"));
        assert!(paths.contains_key("/api/v1/instances/{id}/resources/apply"));
        assert!(paths.contains_key("/api/v1/jobs/{id}"));
        assert!(paths.contains_key("/api/v1/jobs/{id}/artifact"));
        assert!(paths.contains_key("/api/v1/agents/heartbeat"));
        assert!(paths.contains_key("/api/v1/agents/jobs/{job_id}/result"));
        assert!(paths.contains_key("/api/v1/openapi.json"));

        let schemas = parsed["components"]["schemas"]
            .as_object()
            .expect("schemas object");
        for schema_name in [
            "CreateInstanceRequest",
            "CreateInstanceResponse",
            "InstanceActionRequest",
            "InstanceActionResponse",
            "RemoveMode",
            "RemoveInstanceRequest",
            "RemoveInstanceResponse",
            "InstanceProfile",
            "DesktopStatus",
            "InstanceResources",
            "UpdateInstanceRequest",
            "UpdateInstanceResponse",
            "UpdateInstanceResourcesRequest",
            "UpdateInstanceResourcesResponse",
            "ApplyInstanceResourcesResponse",
            "WebappCredentials",
            "JobSummary",
            "HeartbeatAck",
            "AgentJob",
            "JobResultRequest",
            "InstanceSummary",
            "NodeDisk",
            "NodeGpu",
            "NodeHardware",
            "NodeGpuMetric",
            "NodeMetricSample",
            "NodeMetricsResponse",
        ] {
            assert!(
                schemas.contains_key(schema_name),
                "OpenAPI missing schema {schema_name}"
            );
        }

        let schemes = parsed["components"]["securitySchemes"]
            .as_object()
            .expect("securitySchemes object");
        assert!(schemes.contains_key("basicAuth"));
        assert!(schemes.contains_key("bearerAuth"));
    }
}
