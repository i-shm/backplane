//! Integration tests for agent `--once` heartbeat delivery, Bearer auth, and error handling.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::post;
use axum::{Json, Router};
use backplane_agent::client::HeartbeatClient;
use backplane_agent::config::AgentConfig;
use backplane_agent::error::AgentError;
use backplane_agent::run_agent;
use backplane_domain::{
    AgentHeartbeat, HealthStatus, InstanceState, OkResponse, OsFamily, PortMapping, SupportTier,
};
use backplane_platform::{FakePlatform, RuntimeContainer};
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(Clone)]
struct CapturedRequest {
    auth_header: Option<String>,
    heartbeat: AgentHeartbeat,
}

#[derive(Clone, Default)]
struct MockControlState {
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
    reject_with: Option<StatusCode>,
}

async fn handle_heartbeat(
    State(state): State<MockControlState>,
    headers: HeaderMap,
    Json(heartbeat): Json<AgentHeartbeat>,
) -> (StatusCode, Json<OkResponse>) {
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    if let Ok(mut guard) = state.captured.lock() {
        guard.push(CapturedRequest {
            auth_header,
            heartbeat,
        });
    }

    if let Some(status) = state.reject_with {
        return (status, Json(OkResponse { ok: false }));
    }

    (StatusCode::ACCEPTED, Json(OkResponse::ok()))
}

async fn spawn_mock_control(state: MockControlState) -> String {
    let app = Router::new()
        .route("/api/v1/agents/heartbeat", post(handle_heartbeat))
        .with_state(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local mock control server");
    let addr = listener.local_addr().expect("read local addr");

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    format!("http://{addr}")
}

fn no_proxy_client(control_url: &str, token: &str) -> HeartbeatClient {
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("build reqwest client");
    HeartbeatClient::with_client(http, control_url, token)
}

#[tokio::test]
async fn agent_once_posts_heartbeat_with_bearer_auth_and_platform_block() {
    let mock_state = MockControlState::default();
    let control_url = spawn_mock_control(mock_state.clone()).await;

    let node_id = Uuid::parse_str("11111111-2222-3333-4444-555555555555").expect("fixed uuid");
    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-001".to_owned(),
        name: "/hermes-alice".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: "running".to_owned(),
        status_text: Some("Up 12m (healthy)".to_owned()),
        health: Some(HealthStatus::Healthy),
        ports: vec![PortMapping {
            container_port: 9120,
            host_port: Some(19120),
            host_ip: Some("127.0.0.1".to_owned()),
            protocol: "tcp".to_owned(),
        }],
        labels: BTreeMap::from([(
            "backplane.url".to_owned(),
            "https://alice.example.com".to_owned(),
        )]),
    }]));

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "test-bearer-token".to_owned(),
        node_id,
        node_name: "edge-node-1".to_owned(),
        podman_socket: None,
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("agent --once succeeds against mock control");

    let captured = mock_state
        .captured
        .lock()
        .expect("lock captured requests")
        .clone();
    assert_eq!(captured.len(), 1);
    assert_eq!(
        captured[0].auth_header.as_deref(),
        Some("Bearer test-bearer-token")
    );

    let hb = &captured[0].heartbeat;
    assert_eq!(hb.node_id, node_id);
    assert_eq!(hb.node.name, "edge-node-1");
    assert_eq!(hb.platform.os, OsFamily::Linux);
    assert_eq!(hb.platform.tier, SupportTier::Tier1);
    assert_eq!(hb.platform.runtime_version.as_deref(), Some("4.9.3"));
    assert_eq!(hb.instances.len(), 1);
    assert_eq!(hb.instances[0].name, "hermes-alice");
    assert_eq!(hb.instances[0].state, InstanceState::Running);
    assert_eq!(hb.instances[0].health, HealthStatus::Healthy);
    assert_eq!(
        hb.instances[0].url.as_deref(),
        Some("https://alice.example.com")
    );
}

#[tokio::test]
async fn agent_once_fails_when_control_plane_returns_non_2xx() {
    let mock_state = MockControlState {
        captured: Arc::new(Mutex::new(Vec::new())),
        reject_with: Some(StatusCode::UNAUTHORIZED),
    };
    let control_url = spawn_mock_control(mock_state).await;

    let platform = Arc::new(FakePlatform::with_containers(Vec::new()));
    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "bad-token".to_owned(),
        node_id: Uuid::nil(),
        node_name: "edge-node-2".to_owned(),
        podman_socket: None,
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    let err = run_agent(platform, config, client, std::future::pending())
        .await
        .expect_err("agent --once must fail on HTTP 401");

    assert!(matches!(
        err,
        AgentError::ControlPlaneRejected { status: 401, .. }
    ));
}
