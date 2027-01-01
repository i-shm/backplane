//! Backplane control-plane library: HTTP API, SQLite store, OpenAPI export, and embedded SPA assets.

pub mod auth;
pub mod config;
pub mod crypto;
pub mod db;
pub mod error;
pub mod openapi;
pub mod routes;
pub mod static_assets;

use std::path::PathBuf;

use axum::{Router, middleware};
use backplane_domain::Permission;
use chrono::Duration;
use tower_http::trace::TraceLayer;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes as utoipa_routes;

use crate::auth::{
    AgentNonceCache, LoginRateLimiter, SESSION_ABSOLUTE_TTL_SECS, SESSION_IDLE_TTL_SECS,
};
use crate::config::{AuthConfig, ConfiguredUser, DEFAULT_ARCHIVE_ROOT};
use crate::db::{AuditEventInput, DEFAULT_STALE_AFTER_SECS, Store};

/// Shared application state injected into Axum handlers and auth middleware.
#[derive(Debug, Clone)]
pub struct AppState {
    /// SQLite persistence handle.
    pub store: Store,
    /// Pilot Basic/Bearer authentication credentials (bootstrap `owner` + agent Bearer token).
    pub auth: AuthConfig,
    /// Additional statically configured users with explicit RBAC roles.
    pub users: Vec<ConfiguredUser>,
    /// Whether legacy HTTP Basic authentication fallback is accepted alongside session cookies.
    pub allow_basic_auth: bool,
    /// Whether legacy shared global Bearer token (`BACKPLANE_AGENT_TOKEN`) is accepted alongside
    /// per-node HMAC credentials on `/api/v1/agents/*`.
    pub allow_legacy_agent_token: bool,
    /// In-memory per-node nonce replay cache for signed `/api/v1/agents/*` requests (TTL >= 120s).
    pub agent_nonce_cache: AgentNonceCache,
    /// In-memory per-(IP, username) login rate limiter and lockout state.
    pub login_limiter: LoginRateLimiter,
    /// Absolute session lifetime (defaults to 12 hours).
    pub session_absolute_ttl: Duration,
    /// Sliding idle session timeout (defaults to 30 minutes).
    pub session_idle_ttl: Duration,
    /// Heartbeat staleness threshold before a node is marked offline.
    pub stale_after: Duration,
    /// Root directory containing export/archive ZIP artifacts.
    pub archive_root: PathBuf,
}

impl AppState {
    /// Constructs [`AppState`] with default 30-second heartbeat staleness, 12h absolute / 30m
    /// idle session TTLs, legacy Basic fallback enabled, default login rate limiter, and default
    /// single-node pilot archive root.
    #[must_use]
    pub fn new(store: Store, auth: AuthConfig) -> Self {
        Self {
            store,
            auth,
            users: Vec::new(),
            allow_basic_auth: true,
            allow_legacy_agent_token: true,
            agent_nonce_cache: AgentNonceCache::default(),
            login_limiter: LoginRateLimiter::default(),
            session_absolute_ttl: Duration::seconds(SESSION_ABSOLUTE_TTL_SECS),
            session_idle_ttl: Duration::seconds(SESSION_IDLE_TTL_SECS),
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

    /// Configures additional statically defined users with RBAC roles.
    #[must_use]
    pub fn with_users(mut self, users: Vec<ConfiguredUser>) -> Self {
        self.users = users;
        self
    }

    /// Enables or disables legacy HTTP Basic auth fallback (session cookies always remain active).
    #[must_use]
    pub const fn with_basic_auth_enabled(mut self, allow_basic_auth: bool) -> Self {
        self.allow_basic_auth = allow_basic_auth;
        self
    }

    /// Enables or disables legacy global Bearer token fallback on `/api/v1/agents/*`
    /// (per-node signed credentials always remain active).
    #[must_use]
    pub const fn with_legacy_agent_token_enabled(mut self, allow_legacy_agent_token: bool) -> Self {
        self.allow_legacy_agent_token = allow_legacy_agent_token;
        self
    }

    /// Overrides the in-memory agent nonce replay cache (useful in tests).
    #[must_use]
    pub fn with_agent_nonce_cache(mut self, agent_nonce_cache: AgentNonceCache) -> Self {
        self.agent_nonce_cache = agent_nonce_cache;
        self
    }

    /// Overrides the login rate limiter (useful in tests).
    #[must_use]
    pub fn with_login_limiter(mut self, login_limiter: LoginRateLimiter) -> Self {
        self.login_limiter = login_limiter;
        self
    }

    /// Overrides the absolute and idle session timeouts (useful in tests).
    #[must_use]
    pub const fn with_session_ttls(mut self, absolute_ttl: Duration, idle_ttl: Duration) -> Self {
        self.session_absolute_ttl = absolute_ttl;
        self.session_idle_ttl = idle_ttl;
        self
    }

    /// Persists an audit event into SQLite synchronously, logging any storage error without
    /// masking the primary HTTP response.
    pub async fn record_audit(&self, event: AuditEventInput) {
        if let Err(err) = self.store.insert_audit_event(&event).await {
            tracing::error!(
                error = %err,
                action = %event.action,
                actor = %event.actor,
                "failed to persist audit event"
            );
        }
    }
}

/// Builds the complete Axum router with API routes mounted ahead of the embedded SPA fallback.
///
/// [`auth::require_console_auth`] is layered across the full router (including `/auth/session`,
/// `/auth/logout`, API routes, and the static/SPA fallback) so every non-exempt request requires a
/// valid `backplane_session` cookie (preferred) or legacy HTTP Basic credentials (when enabled).
/// Cookie-authenticated state-changing requests additionally enforce `Origin` validation (when
/// present) and session-bound `X-CSRF-Token` verification. Only `GET /healthz`, `POST /auth/login`,
/// and `/api/v1/agents/*` (Bearer-authenticated) are exempted from console auth.
pub fn build_router(state: AppState) -> Router {
    let (public_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::health::healthz))
        .routes(utoipa_routes!(routes::auth::post_login))
        .split_for_parts();

    let (auth_session_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::auth::get_session))
        .routes(utoipa_routes!(routes::auth::post_logout))
        .split_for_parts();

    let (agent_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::heartbeat::post_heartbeat))
        .routes(utoipa_routes!(routes::jobs::post_job_result))
        .split_for_parts();
    let agent_router = agent_router.route_layer(middleware::from_fn_with_state(
        state.clone(),
        auth::require_agent_auth,
    ));

    let (read_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::fleet::get_fleet))
        .routes(utoipa_routes!(routes::nodes::get_node_metrics))
        .routes(utoipa_routes!(routes::jobs::get_job))
        .routes(utoipa_routes!(routes::openapi::get_openapi))
        .split_for_parts();
    let read_router = read_router.route_layer(middleware::from_fn_with_state(
        (state.clone(), Permission::Read),
        auth::require_permission,
    ));

    let (lifecycle_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::instances::post_instance_action))
        .routes(utoipa_routes!(routes::instances::post_instance_remove))
        .split_for_parts();
    let lifecycle_router = lifecycle_router.route_layer(middleware::from_fn_with_state(
        (state.clone(), Permission::InstanceLifecycle),
        auth::require_permission,
    ));

    let (artifact_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::jobs::get_job_artifact))
        .split_for_parts();
    let artifact_router = artifact_router.route_layer(middleware::from_fn_with_state(
        (state.clone(), Permission::DownloadArtifact),
        auth::require_permission,
    ));

    let (instance_admin_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::instances::post_instance))
        .routes(utoipa_routes!(routes::instances::post_instance_update))
        .routes(utoipa_routes!(routes::instances::patch_instance_resources))
        .routes(utoipa_routes!(
            routes::instances::post_instance_resources_apply
        ))
        .split_for_parts();
    let instance_admin_router = instance_admin_router.route_layer(middleware::from_fn_with_state(
        (state.clone(), Permission::InstanceAdmin),
        auth::require_permission,
    ));

    let (audit_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::audit::get_audit))
        .split_for_parts();
    let audit_router = audit_router.route_layer(middleware::from_fn_with_state(
        (state.clone(), Permission::AuditRead),
        auth::require_permission,
    ));

    let (session_admin_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::auth::post_revoke_session))
        .split_for_parts();
    let session_admin_router = session_admin_router.route_layer(middleware::from_fn_with_state(
        (state.clone(), Permission::ManageSessions),
        auth::require_permission,
    ));

    let (node_credentials_router, _) = OpenApiRouter::<AppState>::new()
        .routes(utoipa_routes!(routes::nodes::get_node_credentials))
        .routes(utoipa_routes!(routes::nodes::post_node_credentials))
        .routes(utoipa_routes!(routes::nodes::post_rotate_node_credentials))
        .routes(utoipa_routes!(routes::nodes::delete_node_credentials))
        .split_for_parts();
    let node_credentials_router =
        node_credentials_router.route_layer(middleware::from_fn_with_state(
            (state.clone(), Permission::ManageNodeCredentials),
            auth::require_permission,
        ));

    Router::new()
        .merge(public_router)
        .merge(auth_session_router)
        .merge(agent_router)
        .merge(read_router)
        .merge(lifecycle_router)
        .merge(artifact_router)
        .merge(instance_admin_router)
        .merge(audit_router)
        .merge(session_admin_router)
        .merge(node_credentials_router)
        .fallback(static_assets::fallback_handler)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_console_auth,
        ))
        .layer(middleware::from_fn(
            static_assets::security_headers_middleware,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
