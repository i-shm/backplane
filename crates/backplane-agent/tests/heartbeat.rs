//! Integration tests for agent `--once` heartbeat delivery, Bearer auth, job execution, and safety guards.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::post;
use axum::{Json, Router};
use backplane_agent::client::HeartbeatClient;
use backplane_agent::config::AgentConfig;
use backplane_agent::error::AgentError;
use backplane_agent::run_agent;
use backplane_domain::{
    AgentHeartbeat, AgentJob, CreateInstanceJobPayload, HealthStatus, HeartbeatAck,
    InstanceActionJobPayload, InstanceId, InstanceSpec, InstanceState, JobKind, JobResultRequest,
    JobResultStatus, LABEL_INSTANCE_ID, LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID,
    OkResponse, OsFamily, PortMapping, SupportTier,
};
use backplane_platform::{FakePlatform, FakeRuntimeCall, RuntimeContainer};
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(Clone)]
struct CapturedHeartbeat {
    auth_header: Option<String>,
    heartbeat: AgentHeartbeat,
}

#[derive(Clone)]
struct CapturedJobResult {
    auth_header: Option<String>,
    job_id: String,
    payload: JobResultRequest,
}

#[derive(Clone, Default)]
struct MockControlState {
    captured_heartbeats: Arc<Mutex<Vec<CapturedHeartbeat>>>,
    captured_results: Arc<Mutex<Vec<CapturedJobResult>>>,
    queued_jobs: Arc<Mutex<Vec<AgentJob>>>,
    reject_with: Option<StatusCode>,
}

async fn handle_heartbeat(
    State(state): State<MockControlState>,
    headers: HeaderMap,
    Json(heartbeat): Json<AgentHeartbeat>,
) -> (StatusCode, Json<HeartbeatAck>) {
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    if let Ok(mut guard) = state.captured_heartbeats.lock() {
        guard.push(CapturedHeartbeat {
            auth_header,
            heartbeat,
        });
    }

    if let Some(status) = state.reject_with {
        return (
            status,
            Json(HeartbeatAck {
                ok: false,
                jobs: Vec::new(),
            }),
        );
    }

    let jobs = state
        .queued_jobs
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();

    (StatusCode::ACCEPTED, Json(HeartbeatAck::ok(jobs)))
}

async fn handle_job_result(
    State(state): State<MockControlState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<JobResultRequest>,
) -> (StatusCode, Json<OkResponse>) {
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    if let Ok(mut guard) = state.captured_results.lock() {
        guard.push(CapturedJobResult {
            auth_header,
            job_id,
            payload,
        });
    }

    (StatusCode::OK, Json(OkResponse::ok()))
}

async fn spawn_mock_control(state: MockControlState) -> String {
    let app = Router::new()
        .route("/api/v1/agents/heartbeat", post(handle_heartbeat))
        .route(
            "/api/v1/agents/jobs/{job_id}/result",
            post(handle_job_result),
        )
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
    let temp = tempfile::tempdir().expect("temp data root");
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
        data_root: temp.path().join("instances"),
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("agent --once succeeds against mock control");

    let captured = mock_state
        .captured_heartbeats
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
    let temp = tempfile::tempdir().expect("temp data root");
    let mock_state = MockControlState {
        reject_with: Some(StatusCode::UNAUTHORIZED),
        ..MockControlState::default()
    };
    let control_url = spawn_mock_control(mock_state).await;

    let platform = Arc::new(FakePlatform::with_containers(Vec::new()));
    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "bad-token".to_owned(),
        node_id: Uuid::nil(),
        node_name: "edge-node-2".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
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

#[tokio::test]
async fn agent_executes_create_instance_job_and_posts_succeeded_result() {
    let temp = tempfile::tempdir().expect("temp data root");
    let data_root = temp.path().join("instances");
    let node_id = Uuid::parse_str("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee").expect("fixed uuid");
    let instance_id = InstanceId::deterministic(node_id, "hermes-pilot");

    let spec = InstanceSpec {
        name: "hermes-pilot".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port: 19150,
        data_dir: None,
        memory_bytes: Some(2 * 1024 * 1024 * 1024),
        cpus: Some(1.5),
        shm_bytes: Some(64 * 1024 * 1024),
        env: BTreeMap::from([("HERMES_MODE".to_owned(), "desktop".to_owned())]),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
    })
    .expect("serialize payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-create-1".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(Vec::new()));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: data_root.clone(),
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("agent --once succeeds on create job");

    // Verify FakeRuntime created + started container with managed labels and data dir under root.
    let calls = rt.calls();
    assert_eq!(calls.len(), 2);
    match &calls[0] {
        FakeRuntimeCall::Create(spec) => {
            assert_eq!(spec.name, "hermes-pilot");
            assert_eq!(spec.host_port, 19150);
            assert_eq!(
                spec.labels.get(LABEL_MANAGED).map(String::as_str),
                Some(LABEL_MANAGED_TRUE)
            );
            assert_eq!(
                spec.labels.get(LABEL_INSTANCE_ID).map(String::as_str),
                Some(instance_id.as_str())
            );
            assert_eq!(
                spec.labels.get(LABEL_NODE_ID).map(String::as_str),
                Some(node_id.to_string().as_str())
            );
            assert!(spec.data_dir.is_dir());
            assert!(spec.data_dir.ends_with("hermes-pilot"));
        }
        other => panic!("expected Create call, got {other:?}"),
    }
    assert!(matches!(calls[1], FakeRuntimeCall::Start { .. }));

    // Verify job result was POSTed with Bearer auth and succeeded status.
    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].auth_header.as_deref(),
        Some("Bearer agent-secret")
    );
    assert_eq!(results[0].job_id, "job-create-1");
    assert_eq!(results[0].payload.node_id, node_id);
    assert_eq!(results[0].payload.status, JobResultStatus::Succeeded);
    assert!(results[0].payload.error.is_none());
}

#[tokio::test]
async fn agent_rejects_unmanaged_container_and_reports_failed_result() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-dai");

    let payload_json = serde_json::to_string(&InstanceActionJobPayload {
        instance_id: instance_id.clone(),
        name: "hermes-dai".to_owned(),
    })
    .expect("serialize stop payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-stop-unmanaged".to_owned(),
            kind: JobKind::StopInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    // Existing container without backplane.managed labels!
    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-dai".to_owned(),
        name: "hermes-dai".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: "running".to_owned(),
        status_text: Some("Up 2h".to_owned()),
        health: Some(HealthStatus::Healthy),
        ports: Vec::new(),
        labels: BTreeMap::new(),
    }]));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    let err = run_agent(platform, config, client, std::future::pending())
        .await
        .expect_err("--once must exit non-zero when job fails");
    assert!(matches!(err, AgentError::JobFailed { .. }));

    // Unmanaged container must not have been mutated.
    assert!(rt.calls().is_empty());

    // Failure must still have been reported to control plane.
    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].job_id, "job-stop-unmanaged");
    assert_eq!(results[0].payload.status, JobResultStatus::Failed);
    assert!(
        results[0]
            .payload
            .error
            .as_deref()
            .unwrap_or("")
            .contains("not managed")
    );
}

#[tokio::test]
async fn agent_rejects_data_dir_outside_data_root_without_calling_runtime() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-escape");

    let spec = InstanceSpec {
        name: "hermes-escape".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port: 19155,
        data_dir: Some("/tmp/outside-root".to_owned()),
        memory_bytes: None,
        cpus: None,
        shm_bytes: None,
        env: BTreeMap::new(),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
    })
    .expect("serialize payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-escape".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(Vec::new()));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    let err = run_agent(platform, config, client, std::future::pending())
        .await
        .expect_err("--once must fail on out-of-root data_dir");
    assert!(matches!(err, AgentError::JobFailed { .. }));
    assert!(rt.calls().is_empty());

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].payload.status, JobResultStatus::Failed);
}

#[tokio::test]
async fn agent_deletes_managed_container_and_handles_absent_container_idempotently() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-del");

    let payload_json = serde_json::to_string(&InstanceActionJobPayload {
        instance_id: instance_id.clone(),
        name: "hermes-del".to_owned(),
    })
    .expect("serialize delete payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-del-1".to_owned(),
            kind: JobKind::DeleteInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: payload_json.clone(),
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-del".to_owned(),
        name: "hermes-del".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: "running".to_owned(),
        status_text: Some("Up 5m".to_owned()),
        health: Some(HealthStatus::Healthy),
        ports: Vec::new(),
        labels: BTreeMap::from([
            (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
            (
                LABEL_INSTANCE_ID.to_owned(),
                instance_id.as_str().to_owned(),
            ),
            (LABEL_NODE_ID.to_owned(), node_id.to_string()),
        ]),
    }]));

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        interval_secs: 10,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(
        platform.clone(),
        config.clone(),
        client.clone(),
        std::future::pending(),
    )
    .await
    .expect("first delete succeeds");

    // Second delete when container is already absent succeeds idempotently.
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-del-2".to_owned(),
            kind: JobKind::DeleteInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("second idempotent delete succeeds");

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].payload.status, JobResultStatus::Succeeded);
    assert_eq!(results[1].payload.status, JobResultStatus::Succeeded);
    assert_eq!(
        results[1]
            .payload
            .result
            .as_ref()
            .and_then(|v| v["already_absent"].as_bool()),
        Some(true)
    );
}
