//! Integration tests for control-plane HTTP routes, auth, fleet staleness, and OpenAPI export.

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use backplane_control::config::AuthConfig;
use backplane_control::db::Store;
use backplane_control::{AppState, build_router};
use backplane_domain::{
    AgentHeartbeat, ApiErrorBody, FleetSnapshot, HealthStatus, InstanceState, NodeFacts,
    NodeStatus, OkResponse, OsFamily, PlatformCapabilities, ReportedInstance, RuntimeKind,
    SupportTier,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

fn test_auth() -> AuthConfig {
    AuthConfig {
        admin_user: "admin-user".to_owned(),
        admin_password: "admin-pass-123".to_owned(),
        agent_token: "agent-token-xyz".to_owned(),
    }
}

fn basic_header(user: &str, pass: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))
}

async fn test_app() -> (TempDir, AppState, axum::Router) {
    let dir = tempfile::tempdir().expect("create temp dir");
    let db_path = dir.path().join("api-test.db");
    let url = format!("sqlite://{}", db_path.display());
    let store = Store::connect(&url).await.expect("connect sqlite");
    let state = AppState::new(store, test_auth());
    let router = build_router(state.clone());
    (dir, state, router)
}

async fn body_bytes(response: axum::response::Response) -> Vec<u8> {
    response
        .into_body()
        .collect()
        .await
        .expect("collect response body")
        .to_bytes()
        .to_vec()
}

fn sample_heartbeat(node_id: Uuid, node_name: &str) -> AgentHeartbeat {
    AgentHeartbeat {
        node_id,
        sent_at: Utc::now(),
        node: NodeFacts {
            name: node_name.to_owned(),
            cpu_count: 4,
            memory_total_bytes: 8 * 1024 * 1024 * 1024,
            disk_available_bytes: Some(50 * 1024 * 1024 * 1024),
            podman_version: Some("5.1.0".to_owned()),
            agent_version: "0.1.0".to_owned(),
            labels: BTreeMap::from([("env".to_owned(), "test".to_owned())]),
        },
        platform: PlatformCapabilities {
            os: OsFamily::Linux,
            arch: "aarch64".to_owned(),
            tier: SupportTier::Tier1,
            runtime_kinds: vec![RuntimeKind::PodmanRootless],
            runtime_kind: Some(RuntimeKind::PodmanRootless),
            runtime_version: Some("5.1.0".to_owned()),
            service_manager: "systemd-user".to_owned(),
            ingress_kind: "cloudflared".to_owned(),
            supports_bot_screen: true,
            capabilities: vec!["rootless_podman".to_owned()],
            limitations: Vec::new(),
        },
        instances: vec![ReportedInstance {
            name: "hermes-one".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: InstanceState::Running,
            status_text: Some("Up 30m (healthy)".to_owned()),
            health: HealthStatus::Healthy,
            ports: Vec::new(),
            url: Some("https://one.example.com".to_owned()),
        }],
    }
}

#[tokio::test]
async fn healthz_is_public() {
    let (_dir, _state, app) = test_app().await;

    let response = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");

    assert_eq!(response.status(), StatusCode::OK);
    let body: OkResponse = serde_json::from_slice(&body_bytes(response).await).expect("parse ok");
    assert!(body.ok);
}

#[tokio::test]
async fn fleet_and_openapi_require_basic_auth() {
    let (_dir, _state, app) = test_app().await;

    for path in ["/api/v1/fleet", "/api/v1/openapi.json"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("call router");
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "path={path}");
        assert_eq!(
            resp.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        let err: ApiErrorBody =
            serde_json::from_slice(&body_bytes(resp).await).expect("parse ApiErrorBody");
        assert_eq!(err.error.code, "unauthorized");
    }

    let ok_openapi = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/openapi.json")
                .header(
                    header::AUTHORIZATION,
                    basic_header("admin-user", "admin-pass-123"),
                )
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");

    assert_eq!(ok_openapi.status(), StatusCode::OK);
    let spec: serde_json::Value =
        serde_json::from_slice(&body_bytes(ok_openapi).await).expect("valid openapi json");
    let paths = spec["paths"].as_object().expect("paths object");
    assert!(paths.contains_key("/healthz"));
    assert!(paths.contains_key("/api/v1/fleet"));
    assert!(paths.contains_key("/api/v1/agents/heartbeat"));
    assert!(paths.contains_key("/api/v1/openapi.json"));
}

#[tokio::test]
async fn heartbeat_requires_bearer_and_populates_fleet_with_platform() {
    let (_dir, _state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let hb = sample_heartbeat(node_id, "node-api-1");
    let payload = serde_json::to_vec(&hb).expect("serialize heartbeat");

    // Missing Bearer token -> 401 JSON.
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload.clone()))
                .expect("build request"),
        )
        .await
        .expect("call router");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Valid Bearer token -> 202 Accepted.
    let accepted = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(payload))
                .expect("build request"),
        )
        .await
        .expect("call router");
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);

    // GET /api/v1/fleet with Basic auth returns node + platform + instance.
    let fleet_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(
                    header::AUTHORIZATION,
                    basic_header("admin-user", "admin-pass-123"),
                )
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");
    assert_eq!(fleet_resp.status(), StatusCode::OK);
    let snapshot: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_resp).await).expect("parse fleet snapshot");
    assert_eq!(snapshot.nodes.len(), 1);
    assert_eq!(snapshot.nodes[0].id, node_id);
    assert_eq!(snapshot.nodes[0].status, NodeStatus::Online);
    assert_eq!(
        snapshot.nodes[0].platform.as_ref().map(|p| p.os),
        Some(OsFamily::Linux)
    );
    assert_eq!(snapshot.instances.len(), 1);
    assert_eq!(snapshot.instances[0].name, "hermes-one");
    assert_eq!(snapshot.instances[0].state, InstanceState::Running);
}

#[tokio::test]
async fn fleet_marks_stale_node_offline_after_threshold() {
    let (_dir, state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let hb = sample_heartbeat(node_id, "node-stale-api");

    // Seed a heartbeat 45 seconds in the past (> 30s threshold).
    state
        .store
        .upsert_heartbeat(&hb, Utc::now() - Duration::seconds(45))
        .await
        .expect("seed old heartbeat");

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(
                    header::AUTHORIZATION,
                    basic_header("admin-user", "admin-pass-123"),
                )
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");

    assert_eq!(resp.status(), StatusCode::OK);
    let snapshot: FleetSnapshot =
        serde_json::from_slice(&body_bytes(resp).await).expect("parse fleet");
    assert_eq!(snapshot.nodes[0].status, NodeStatus::Offline);
    assert_eq!(snapshot.instances[0].health, HealthStatus::Unknown);
    assert_eq!(snapshot.instances[0].state, InstanceState::Degraded);
}

#[tokio::test]
async fn unknown_api_route_returns_json_404_not_html() {
    let (_dir, _state, app) = test_app().await;

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/does-not-exist")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");

    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("application/json"),
        "expected JSON content-type, got {content_type}"
    );
    let err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(resp).await).expect("parse ApiErrorBody");
    assert_eq!(err.error.code, "not_found");
}
