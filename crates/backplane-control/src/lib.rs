//! Backplane control-plane library: HTTP API, SQLite store, OpenAPI export, and embedded SPA assets.

pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod openapi;
pub mod routes;
pub mod static_assets;

use std::path::PathBuf;

use axum::{Router, middleware};
use chrono::Duration;
use tower_http::trace::TraceLayer;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes as utoipa_routes;

use crate::config::{AuthConfig, DEFAULT_ARCHIVE_ROOT};
use crate::db::{DEFAULT_STALE_AFTER_SECS, Store};

/// Shared application state injected into Axum handlers and auth middleware.
#[derive(Debug, Clone)]
pub struct AppState {
    /// SQLite persistence handle.
    pub store: Store,
    /// Pilot Basic/Bearer authentication credentials.
    pub auth: AuthConfig,
    /// Heartbeat staleness threshold before a node is marked offline.
    pub stale_after: Duration,
    /// Root directory containing export/archive ZIP artifacts.
    pub archive_root: PathBuf,
}

impl AppState {
    /// Constructs [`AppState`] with the default 30-second heartbeat staleness threshold and
    /// default single-node pilot archive root.
    #[must_use]
    pub fn new(store: Store, auth: AuthConfig) -> Self {
        Self {
            store,
            auth,
            stale_after: Duration::seconds(DEFAULT_STALE_AFTER_SECS),
            archive_root: PathBuf::from(DEFAULT_ARCHIVE_ROOT),
        }
    }

    /// Overrides the configured archive root directory used for job artifact downloads.
    #[must_use]
    pub fn with_archive_root(mut self, archive_root: PathBuf) -> Self {
        self.archive_root = archive_root;
        self
    }
}

/// Builds the complete Axum router with API routes mounted ahead of the embedded SPA fallback.
///
/// [`auth::require_console_basic`] is layered across the full router (including the static/SPA
/// fallback) so that every non-exempt request requires HTTP Basic admin credentials and prompts
/// browsers via `WWW-Authenticate: Basic realm="Backplane"`. Only `GET /healthz` (exact path) and
/// `/api/v1/agents/*` (Bearer-authenticated) are exempted. Admin API routes also retain their
/// route-level Basic middleware, and unknown non-agent `/api/*` paths are Basic auth-gated first
/// and return JSON `404 Not Found` once authenticated.
pub fn build_router(state: AppState) -> Router {
    let (public_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::health::healthz))
        .split_for_parts();

    let (agent_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::heartbeat::post_heartbeat))
        .routes(utoipa_routes!(routes::jobs::post_job_result))
        .split_for_parts();
    let agent_router = agent_router.route_layer(middleware::from_fn_with_state(
        state.clone(),
        auth::require_agent_bearer,
    ));

    let (admin_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::fleet::get_fleet))
        .routes(utoipa_routes!(routes::nodes::get_node_metrics))
        .routes(utoipa_routes!(routes::instances::post_instance))
        .routes(utoipa_routes!(routes::instances::post_instance_action))
        .routes(utoipa_routes!(routes::instances::post_instance_remove))
        .routes(utoipa_routes!(routes::instances::post_instance_update))
        .routes(utoipa_routes!(routes::instances::patch_instance_resources))
        .routes(utoipa_routes!(
            routes::instances::post_instance_resources_apply
        ))
        .routes(utoipa_routes!(routes::jobs::get_job))
        .routes(utoipa_routes!(routes::jobs::get_job_artifact))
        .routes(utoipa_routes!(routes::openapi::get_openapi))
        .split_for_parts();
    let admin_router = admin_router.route_layer(middleware::from_fn_with_state(
        state.clone(),
        auth::require_admin_basic,
    ));

    Router::new()
        .merge(public_router)
        .merge(agent_router)
        .merge(admin_router)
        .fallback(static_assets::fallback_handler)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_console_basic,
        ))
        .layer(middleware::from_fn(
            static_assets::security_headers_middleware,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
