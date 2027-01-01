//! Integration tests for agent `--once` heartbeat delivery, Bearer auth, job execution, and safety guards.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::routing::{get, post};
use axum::{Json, Router};
use backplane_agent::client::HeartbeatClient;
use backplane_agent::config::AgentConfig;
use backplane_agent::error::AgentError;
use backplane_agent::run_agent;
use backplane_domain::{
    AGENT_HEADER_NODE, AGENT_HEADER_NONCE, AGENT_HEADER_SIGNATURE, AGENT_HEADER_TIMESTAMP,
    AgentHeartbeat, AgentJob, ArchiveArtifactResult, CreateInstanceJobPayload, HERMES_GATEWAY_CMD,
    HealthStatus, HeartbeatAck, InstanceActionJobPayload, InstanceId, InstanceProfile,
    InstanceSpec, InstanceState, JobKind, JobResultRequest, JobResultStatus, LABEL_INSTANCE_ID,
    LABEL_MANAGED, LABEL_MANAGED_TRUE, LABEL_NODE_ID, LABEL_PROFILE, LABEL_URL, NodeDisk, NodeGpu,
    NodeGpuMetric, NodeHardware, NodeMetricSample, OkResponse, OsFamily, PortMapping, RemoveMode,
    SupportTier, UpdateInstanceJobPayload, WebappProvisioning, sign_agent_request,
};
use backplane_platform::{
    ContainerRuntime, ExecOutput, FakePlatform, FakeRuntimeCall, HostFacts, PlatformError,
    RuntimeContainer,
};
use chrono::Utc;
use tokio::net::TcpListener;
use uuid::Uuid;

#[derive(Clone)]
struct CapturedHeartbeat {
    auth_header: Option<String>,
    node_header: Option<String>,
    timestamp_header: Option<String>,
    nonce_header: Option<String>,
    signature_header: Option<String>,
    raw_body: Vec<u8>,
    heartbeat: AgentHeartbeat,
}

#[derive(Clone)]
struct CapturedJobResult {
    auth_header: Option<String>,
    node_header: Option<String>,
    timestamp_header: Option<String>,
    nonce_header: Option<String>,
    signature_header: Option<String>,
    raw_body: Vec<u8>,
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
    raw_body: Bytes,
) -> (StatusCode, Json<HeartbeatAck>) {
    let heartbeat: AgentHeartbeat =
        serde_json::from_slice(&raw_body).expect("decode captured heartbeat JSON");
    let header_str = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned)
    };
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    if let Ok(mut guard) = state.captured_heartbeats.lock() {
        guard.push(CapturedHeartbeat {
            auth_header,
            node_header: header_str(AGENT_HEADER_NODE),
            timestamp_header: header_str(AGENT_HEADER_TIMESTAMP),
            nonce_header: header_str(AGENT_HEADER_NONCE),
            signature_header: header_str(AGENT_HEADER_SIGNATURE),
            raw_body: raw_body.to_vec(),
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
    raw_body: Bytes,
) -> (StatusCode, Json<OkResponse>) {
    let payload: JobResultRequest =
        serde_json::from_slice(&raw_body).expect("decode captured job result JSON");
    let header_str = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned)
    };
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    if let Ok(mut guard) = state.captured_results.lock() {
        guard.push(CapturedJobResult {
            auth_header,
            node_header: header_str(AGENT_HEADER_NODE),
            timestamp_header: header_str(AGENT_HEADER_TIMESTAMP),
            nonce_header: header_str(AGENT_HEADER_NONCE),
            signature_header: header_str(AGENT_HEADER_SIGNATURE),
            raw_body: raw_body.to_vec(),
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

async fn spawn_instance_http_fixture(statuses: Vec<StatusCode>) -> (u16, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_handler = hits.clone();
    let statuses = Arc::new(statuses);

    let app = Router::new().route(
        "/",
        get(move || {
            let hits = hits_handler.clone();
            let statuses = statuses.clone();
            async move {
                let idx = hits.fetch_add(1, Ordering::SeqCst);
                let status = statuses
                    .get(idx)
                    .or_else(|| statuses.last())
                    .copied()
                    .unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
                let mut headers = HeaderMap::new();
                if status == StatusCode::FOUND {
                    headers.insert(header::LOCATION, HeaderValue::from_static("/login"));
                }
                (status, headers, "")
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local instance HTTP fixture");
    let port = listener.local_addr().expect("read fixture addr").port();

    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    (port, hits)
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
        restart_count: None,
        version: Some("1.1.0".to_owned()),
        image_digest: Some("sha256:999999".to_owned()),
        image_created_at: Some("2026-12-27T00:00:00Z".to_owned()),
    }]));

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "test-bearer-token".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "edge-node-1".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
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
    assert_eq!(hb.instances[0].version.as_deref(), Some("1.1.0"));
    assert_eq!(
        hb.instances[0].image_digest.as_deref(),
        Some("sha256:999999")
    );
    assert_eq!(
        hb.instances[0].image_created_at.as_deref(),
        Some("2026-12-27T00:00:00Z")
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
        agent_secret: None,
        node_id: Uuid::nil(),
        node_name: "edge-node-2".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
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

    // Local HTTP fixture returns 503 on the first probe, then 302 Found once ready.
    let (host_port, probe_hits) =
        spawn_instance_http_fixture(vec![StatusCode::SERVICE_UNAVAILABLE, StatusCode::FOUND]).await;

    let spec = InstanceSpec {
        name: "hermes-pilot".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port,
        profile: InstanceProfile::Desktop,
        public_url: None,
        data_dir: None,
        memory_bytes: Some(2 * 1024 * 1024 * 1024),
        cpus: Some(1.5),
        shm_bytes: Some(64 * 1024 * 1024),
        pids_limit: Some(512),
        disk_bytes: None,
        env: BTreeMap::from([("HERMES_MODE".to_owned(), "desktop".to_owned())]),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
        webapp: None,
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
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: data_root.clone(),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 3,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("agent --once succeeds on create job after readiness 302");

    // Verify FakeRuntime created + started container with explicit Hermes command and managed labels.
    let calls = rt.calls();
    assert_eq!(calls.len(), 2);
    match &calls[0] {
        FakeRuntimeCall::Create(spec) => {
            assert_eq!(spec.name, "hermes-pilot");
            assert_eq!(spec.host_port, host_port);
            let cmd_refs: Vec<&str> = spec.command.iter().map(String::as_str).collect();
            assert_eq!(cmd_refs.as_slice(), HERMES_GATEWAY_CMD);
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
            assert_eq!(
                spec.labels.get(LABEL_PROFILE).map(String::as_str),
                Some("desktop")
            );
            assert_eq!(spec.pids_limit, Some(512));
            assert!(spec.data_dir.is_dir());
            assert!(spec.data_dir.ends_with("hermes-pilot"));
        }
        other => panic!("expected Create call, got {other:?}"),
    }
    assert!(matches!(calls[1], FakeRuntimeCall::Start { .. }));
    assert!(
        probe_hits.load(Ordering::SeqCst) >= 2,
        "expected readiness probe to retry after 503 until 302"
    );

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
    assert_eq!(
        results[0]
            .payload
            .result
            .as_ref()
            .and_then(|v| v["ready"].as_bool()),
        Some(true)
    );
    assert!(results[0].payload.error.is_none());
}

#[tokio::test]
async fn agent_create_rolls_back_and_reports_failed_when_container_exits_after_start() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-exits");
    let (host_port, _hits) = spawn_instance_http_fixture(vec![StatusCode::FOUND]).await;

    let spec = InstanceSpec {
        name: "hermes-exits".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port,
        profile: InstanceProfile::Headless,
        public_url: None,
        data_dir: None,
        memory_bytes: None,
        cpus: None,
        shm_bytes: None,
        pids_limit: None,
        disk_bytes: None,
        env: BTreeMap::new(),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
        webapp: None,
    })
    .expect("serialize payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-create-exit".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(Vec::new()));
    let rt = platform.fake_runtime();
    rt.set_post_start_state(Some("exited".to_owned()));

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    let err = run_agent(platform, config, client, std::future::pending())
        .await
        .expect_err("create must fail when container exits immediately");
    assert!(matches!(err, AgentError::JobFailed { .. }));

    let calls = rt.calls();
    assert_eq!(calls.len(), 3);
    assert!(matches!(calls[0], FakeRuntimeCall::Create(_)));
    assert!(matches!(calls[1], FakeRuntimeCall::Start { .. }));
    assert!(matches!(
        &calls[2],
        FakeRuntimeCall::Remove {
            target,
            expected_instance_id,
            force: true,
        } if target == "hermes-exits" && expected_instance_id == instance_id.as_str()
    ));
    assert!(matches!(
        rt.inspect_container("hermes-exits").await,
        Err(PlatformError::NotFound { .. })
    ));

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].job_id, "job-create-exit");
    assert_eq!(results[0].payload.status, JobResultStatus::Failed);
    let error_text = results[0].payload.error.as_deref().unwrap_or("");
    assert!(error_text.contains("not running"));
    assert!(error_text.contains("rolled back"));
}

#[tokio::test]
async fn agent_create_rolls_back_and_reports_failed_when_http_stays_503() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-503");
    let (host_port, probe_hits) =
        spawn_instance_http_fixture(vec![StatusCode::SERVICE_UNAVAILABLE]).await;

    let spec = InstanceSpec {
        name: "hermes-503".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port,
        profile: InstanceProfile::Headless,
        public_url: None,
        data_dir: None,
        memory_bytes: None,
        cpus: None,
        shm_bytes: None,
        pids_limit: None,
        disk_bytes: None,
        env: BTreeMap::new(),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
        webapp: None,
    })
    .expect("serialize payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-create-503".to_owned(),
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
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 1,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    let err = run_agent(platform, config, client, std::future::pending())
        .await
        .expect_err("create must fail when HTTP probe stays 503");
    assert!(matches!(err, AgentError::JobFailed { .. }));
    assert!(probe_hits.load(Ordering::SeqCst) >= 1);

    let calls = rt.calls();
    assert_eq!(calls.len(), 3);
    assert!(matches!(calls[0], FakeRuntimeCall::Create(_)));
    assert!(matches!(calls[1], FakeRuntimeCall::Start { .. }));
    assert!(matches!(
        &calls[2],
        FakeRuntimeCall::Remove {
            target,
            force: true,
            ..
        } if target == "hermes-503"
    ));
    assert!(matches!(
        rt.inspect_container("hermes-503").await,
        Err(PlatformError::NotFound { .. })
    ));

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].job_id, "job-create-503");
    assert_eq!(results[0].payload.status, JobResultStatus::Failed);
    let error_text = results[0].payload.error.as_deref().unwrap_or("");
    assert!(error_text.contains("503"));
    assert!(error_text.contains("rolled back"));
}

#[tokio::test]
async fn agent_start_and_restart_report_failed_without_removing_container_on_readiness_failure() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-flaky");
    let (host_port, _hits) =
        spawn_instance_http_fixture(vec![StatusCode::SERVICE_UNAVAILABLE]).await;

    let payload_json = serde_json::to_string(&InstanceActionJobPayload {
        instance_id: instance_id.clone(),
        name: "hermes-flaky".to_owned(),
        host_port: Some(host_port),
        data_dir: None,
        delete_data: false,
    })
    .expect("serialize action payload");

    let mock_state = MockControlState::default();
    let control_url = spawn_mock_control(mock_state.clone()).await;

    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-flaky".to_owned(),
        name: "hermes-flaky".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: "exited".to_owned(),
        status_text: Some("Exited (0)".to_owned()),
        health: None,
        ports: vec![PortMapping {
            container_port: 9120,
            host_port: Some(host_port),
            host_ip: Some("127.0.0.1".to_owned()),
            protocol: "tcp".to_owned(),
        }],
        labels: BTreeMap::from([
            (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
            (
                LABEL_INSTANCE_ID.to_owned(),
                instance_id.as_str().to_owned(),
            ),
            (LABEL_NODE_ID.to_owned(), node_id.to_string()),
        ]),
        restart_count: None,
        version: None,
        image_digest: None,
        image_created_at: None,
    }]));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 1,
        once: true,
    };
    let client = no_proxy_client(&control_url, &config.agent_token);

    // 1. Start fails readiness (HTTP 503) and leaves container intact.
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-start-503".to_owned(),
            kind: JobKind::StartInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: payload_json.clone(),
        });

    let start_err = run_agent(
        platform.clone(),
        config.clone(),
        client.clone(),
        std::future::pending(),
    )
    .await
    .expect_err("start must fail when readiness HTTP stays 503");
    assert!(matches!(start_err, AgentError::JobFailed { .. }));
    assert!(
        rt.inspect_container("hermes-flaky").await.is_ok(),
        "start readiness failure must leave container in place"
    );

    // 2. Restart fails readiness (container exits) and leaves container intact.
    rt.set_post_start_state(Some("exited".to_owned()));
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-restart-exit".to_owned(),
            kind: JobKind::RestartInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    let restart_err = run_agent(platform, config, client, std::future::pending())
        .await
        .expect_err("restart must fail when container exits");
    assert!(matches!(restart_err, AgentError::JobFailed { .. }));
    assert!(
        rt.inspect_container("hermes-flaky").await.is_ok(),
        "restart readiness failure must leave container in place"
    );
    assert!(
        rt.calls()
            .iter()
            .all(|call| !matches!(call, FakeRuntimeCall::Remove { .. })),
        "start/restart readiness failures must never remove the container"
    );

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].job_id, "job-start-503");
    assert_eq!(results[0].payload.status, JobResultStatus::Failed);
    assert_eq!(results[1].job_id, "job-restart-exit");
    assert_eq!(results[1].payload.status, JobResultStatus::Failed);
}

#[tokio::test]
async fn agent_rejects_unmanaged_container_and_reports_failed_result() {
    let temp = tempfile::tempdir().expect("temp data root");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-dai");

    let payload_json = serde_json::to_string(&InstanceActionJobPayload {
        instance_id: instance_id.clone(),
        name: "hermes-dai".to_owned(),
        host_port: None,
        data_dir: None,
        delete_data: false,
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
        restart_count: None,
        version: None,
        image_digest: None,
        image_created_at: None,
    }]));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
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
        profile: InstanceProfile::Headless,
        public_url: None,
        data_dir: Some("/tmp/outside-root".to_owned()),
        memory_bytes: None,
        cpus: None,
        shm_bytes: None,
        pids_limit: None,
        disk_bytes: None,
        env: BTreeMap::new(),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
        webapp: None,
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
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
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

    // Delete jobs must not probe HTTP even when host_port is present and returns 503.
    let (host_port, probe_hits) =
        spawn_instance_http_fixture(vec![StatusCode::SERVICE_UNAVAILABLE]).await;

    let payload_json = serde_json::to_string(&InstanceActionJobPayload {
        instance_id: instance_id.clone(),
        name: "hermes-del".to_owned(),
        host_port: Some(host_port),
        data_dir: None,
        delete_data: false,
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
        restart_count: None,
        version: None,
        image_digest: None,
        image_created_at: None,
    }]));

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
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

    assert_eq!(
        probe_hits.load(Ordering::SeqCst),
        0,
        "delete jobs must not probe instance HTTP readiness"
    );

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

#[tokio::test]
async fn agent_executes_export_and_archive_jobs_without_readiness_probe() {
    let temp = tempfile::tempdir().expect("temp data root");
    let data_root = temp.path().join("data/instances");
    let archive_root = temp.path().join("data/archives");
    let inst_dir = data_root.join("hermes-arc");
    std::fs::create_dir_all(inst_dir.join("state")).expect("create state dir");
    std::fs::write(inst_dir.join("notes.txt"), b"backup-me").expect("write file");
    std::fs::write(inst_dir.join("gateway.lock"), b"lock").expect("write lock");
    std::fs::write(inst_dir.join("state/a.heartbeat"), b"hb").expect("write heartbeat");

    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-arc");

    // Export and archive must not probe HTTP even when host_port returns 503.
    let (host_port, probe_hits) =
        spawn_instance_http_fixture(vec![StatusCode::SERVICE_UNAVAILABLE]).await;

    let mock_state = MockControlState::default();
    let control_url = spawn_mock_control(mock_state.clone()).await;

    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-arc".to_owned(),
        name: "hermes-arc".to_owned(),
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
        restart_count: None,
        version: None,
        image_digest: None,
        image_created_at: None,
    }]));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root: data_root.clone(),
        archive_root: Some(archive_root.clone()),
        interval_secs: 10,
        ready_timeout_secs: 2,
        once: true,
    };
    let client = no_proxy_client(&control_url, &config.agent_token);

    // 1. Export job keeps container running and produces ZIP artifact metadata.
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-export-1".to_owned(),
            kind: JobKind::ExportInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: instance_id.clone(),
                name: "hermes-arc".to_owned(),
                host_port: Some(host_port),
                data_dir: None,
                delete_data: false,
            })
            .expect("serialize export payload"),
        });

    run_agent(
        platform.clone(),
        config.clone(),
        client.clone(),
        std::future::pending(),
    )
    .await
    .expect("export job succeeds");
    assert!(rt.inspect_container("hermes-arc").await.is_ok());
    assert!(inst_dir.is_dir());

    // 2. Archive job with delete_data=true creates ZIP, removes container, and removes data dir.
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-archive-1".to_owned(),
            kind: JobKind::ArchiveInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: instance_id.clone(),
                name: "hermes-arc".to_owned(),
                host_port: Some(host_port),
                data_dir: None,
                delete_data: true,
            })
            .expect("serialize archive payload"),
        });

    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("archive job succeeds");

    assert_eq!(
        probe_hits.load(Ordering::SeqCst),
        0,
        "export/archive jobs must not probe instance HTTP readiness"
    );
    assert!(matches!(
        rt.inspect_container("hermes-arc").await,
        Err(PlatformError::NotFound { .. })
    ));
    assert!(
        !inst_dir.exists(),
        "archive with delete_data=true must delete data dir"
    );

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 2);

    let export_artifact: ArchiveArtifactResult = serde_json::from_value(
        results[0]
            .payload
            .result
            .clone()
            .expect("export result JSON"),
    )
    .expect("decode export artifact result");
    assert_eq!(export_artifact.mode, RemoveMode::Export);
    assert!(std::path::Path::new(&export_artifact.archive_path).is_file());
    assert_eq!(export_artifact.sha256.len(), 64);

    let archive_artifact: ArchiveArtifactResult = serde_json::from_value(
        results[1]
            .payload
            .result
            .clone()
            .expect("archive result JSON"),
    )
    .expect("decode archive artifact result");
    assert_eq!(archive_artifact.mode, RemoveMode::Archive);
    assert!(std::path::Path::new(&archive_artifact.archive_path).is_file());
    assert_eq!(archive_artifact.sha256.len(), 64);
}

#[tokio::test]
async fn agent_executes_update_instance_job_with_readiness_and_backup_cleanup() {
    let temp = tempfile::tempdir().expect("temp data root");
    let data_root = temp.path().join("instances");
    let inst_data = data_root.join("hermes-up");
    std::fs::create_dir_all(&inst_data).expect("create existing data dir");
    std::fs::write(inst_data.join("state.json"), b"{\"keep\":true}").expect("write state");

    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-up");
    let (host_port, probe_hits) =
        spawn_instance_http_fixture(vec![StatusCode::SERVICE_UNAVAILABLE, StatusCode::OK]).await;

    let old_spec = InstanceSpec {
        name: "hermes-up".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
        host_port,
        profile: InstanceProfile::Desktop,
        public_url: None,
        data_dir: None,
        memory_bytes: Some(4 * 1024 * 1024 * 1024),
        cpus: Some(2.0),
        shm_bytes: Some(512 * 1024 * 1024),
        pids_limit: Some(512),
        disk_bytes: None,
        env: BTreeMap::from([("HERMES_ENV".to_owned(), "prod".to_owned())]),
    };
    let mut new_spec = old_spec.clone();
    new_spec.image = "ghcr.io/hermes/hermes-desktop:v2".to_owned();
    new_spec.pids_limit = Some(1024);

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-update-ok".to_owned(),
            kind: JobKind::UpdateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&UpdateInstanceJobPayload {
                instance_id: instance_id.clone(),
                old_spec,
                new_spec,
                target_revision: 2,
            })
            .expect("serialize update payload"),
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-up-v1".to_owned(),
        name: "hermes-up".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
        state: "running".to_owned(),
        status_text: Some("Up 30m".to_owned()),
        health: Some(HealthStatus::Healthy),
        ports: vec![PortMapping {
            container_port: 9120,
            host_port: Some(host_port),
            host_ip: Some("127.0.0.1".to_owned()),
            protocol: "tcp".to_owned(),
        }],
        labels: BTreeMap::from([
            (LABEL_MANAGED.to_owned(), LABEL_MANAGED_TRUE.to_owned()),
            (
                LABEL_INSTANCE_ID.to_owned(),
                instance_id.as_str().to_owned(),
            ),
            (LABEL_NODE_ID.to_owned(), node_id.to_string()),
            (LABEL_PROFILE.to_owned(), "desktop".to_owned()),
        ]),
        restart_count: None,
        version: Some("1.0.0".to_owned()),
        image_digest: Some("sha256:v1".to_owned()),
        image_created_at: None,
    }]));
    let rt = platform.fake_runtime();

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root,
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 3,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("update job succeeds after readiness OK");

    assert!(probe_hits.load(Ordering::SeqCst) >= 2);
    assert!(
        inst_data.join("state.json").is_file(),
        "data directory must be preserved across container update"
    );

    let live = rt
        .inspect_container("hermes-up")
        .await
        .expect("updated container exists");
    assert_eq!(live.image, "ghcr.io/hermes/hermes-desktop:v2");
    assert_eq!(live.state, "running");
    assert_eq!(
        rt.list_containers().await.expect("list").len(),
        1,
        "backup container must be removed after successful update"
    );

    // Verify call order: Stop -> Rename -> Create -> Start -> Remove(backup).
    let calls = rt.calls();
    assert_eq!(calls.len(), 5);
    assert!(matches!(calls[0], FakeRuntimeCall::Stop { .. }));
    assert!(matches!(calls[1], FakeRuntimeCall::Rename { .. }));
    match &calls[2] {
        FakeRuntimeCall::Create(spec) => {
            assert_eq!(spec.image, "ghcr.io/hermes/hermes-desktop:v2");
            assert_eq!(spec.pids_limit, Some(1024));
            assert_eq!(
                spec.labels.get(LABEL_PROFILE).map(String::as_str),
                Some("desktop")
            );
        }
        other => panic!("expected Create at index 2, got {other:?}"),
    }
    assert!(matches!(calls[3], FakeRuntimeCall::Start { .. }));
    assert!(matches!(
        &calls[4],
        FakeRuntimeCall::Remove {
            target,
            force: true,
            ..
        } if target.starts_with("hermes-up-update-backup-")
    ));

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].payload.status, JobResultStatus::Succeeded);
    let val = results[0].payload.result.as_ref().expect("result JSON");
    assert_eq!(val["action"], "update");
    assert_eq!(val["image"], "ghcr.io/hermes/hermes-desktop:v2");
    assert_eq!(val["backup_removed"], true);
}

#[tokio::test]
async fn agent_create_provisions_webapp_and_probes_version_without_leaking_password() {
    let temp = tempfile::tempdir().expect("temp data root");
    let data_root = temp.path().join("instances");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-web-ok");
    let (host_port, _hits) = spawn_instance_http_fixture(vec![StatusCode::OK]).await;

    let spec = InstanceSpec {
        name: "hermes-web-ok".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port,
        profile: InstanceProfile::Desktop,
        public_url: Some("https://web-ok.example.com".to_owned()),
        data_dir: None,
        memory_bytes: Some(4 * 1024 * 1024 * 1024),
        cpus: Some(2.0),
        shm_bytes: Some(512 * 1024 * 1024),
        pids_limit: Some(512),
        disk_bytes: None,
        env: BTreeMap::new(),
    };
    let payload_json = serde_json::to_string(&CreateInstanceJobPayload {
        instance_id: instance_id.clone(),
        revision: 1,
        spec,
        webapp: Some(WebappProvisioning {
            username: "admin".to_owned(),
            password: "one-time-secret-value".to_owned(),
            public_url: Some("https://web-ok.example.com".to_owned()),
        }),
    })
    .expect("serialize create payload");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-web-ok".to_owned(),
            kind: JobKind::CreateInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json,
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(Vec::new()));
    let rt = platform.fake_runtime();
    rt.set_exec_handler(|_target, spec| {
        if spec.cmd == vec!["/opt/hermes/.venv/bin/python", "-c", "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())", "--version"] {
            return Ok(ExecOutput {
                exit_code: 0,
                stdout: "hermes 1.8.2\n".to_owned(),
                stderr: String::new(),
            });
        }
        Ok(ExecOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
        })
    });

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "agent-secret".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "pangolin-test".to_owned(),
        podman_socket: None,
        data_root,
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 3,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("create with webapp provisioning succeeds");

    // Verify backplane.url label was applied on create.
    match &rt.calls()[0] {
        FakeRuntimeCall::Create(spec) => {
            assert_eq!(
                spec.labels.get(LABEL_URL).map(String::as_str),
                Some("https://web-ok.example.com")
            );
        }
        other => panic!("expected Create call, got {other:?}"),
    }

    // Verify exec sequence: 4 config sets + password stdin + version probe.
    let execs = rt.exec_calls();
    assert_eq!(execs.len(), 6);
    assert_eq!(
        execs[0].cmd,
        vec![
            "/opt/hermes/.venv/bin/python",
            "-c",
            "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
            "config",
            "set",
            "webapp.enabled",
            "true"
        ]
    );
    assert_eq!(
        execs[1].cmd,
        vec![
            "/opt/hermes/.venv/bin/python",
            "-c",
            "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
            "config",
            "set",
            "webapp.host",
            "0.0.0.0"
        ]
    );
    assert_eq!(
        execs[2].cmd,
        vec![
            "/opt/hermes/.venv/bin/python",
            "-c",
            "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
            "config",
            "set",
            "webapp.port",
            "9120"
        ]
    );
    assert_eq!(
        execs[3].cmd,
        vec![
            "/opt/hermes/.venv/bin/python",
            "-c",
            "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
            "config",
            "set",
            "webapp.public_url",
            "https://web-ok.example.com"
        ]
    );
    assert_eq!(
        execs[4].cmd,
        vec![
            "/opt/hermes/.venv/bin/python",
            "-c",
            "import os,sys; os.environ.setdefault(\"HERMES_HOME\",\"/opt/data\"); os.environ.setdefault(\"HOME\",\"/opt/data\"); os.environ.setdefault(\"HERMES_SITE\",\"/opt/hermes\"); os.environ.setdefault(\"PATH\",\"/opt/hermes/bin:/opt/hermes/.venv/bin:/usr/local/bin:/usr/bin:/bin\"); sys.argv[0]=\"hermes\"; sys.path.insert(0, \"/opt/hermes\"); from hermes_cli.main import main; sys.exit(main())",
            "webapp",
            "password",
            "--username",
            "admin",
            "--password-stdin"
        ]
    );
    assert_eq!(
        rt.exec_stdins()[4].as_deref(),
        Some(b"one-time-secret-value\n".as_slice())
    );
    assert_eq!(execs[5].cmd.last().map(String::as_str), Some("--version"));

    // Job result contains version & webapp_provisioned, NEVER the password.
    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].payload.status, JobResultStatus::Succeeded);
    let result_json = serde_json::to_string(&results[0].payload).expect("encode job result");
    assert!(
        !result_json.contains("one-time-secret-value"),
        "password must never be reported in job results"
    );
    let val = results[0].payload.result.as_ref().expect("result JSON");
    assert_eq!(val["webapp_provisioned"], true);
    assert_eq!(val["webapp_username"], "admin");
    assert_eq!(val["version"], "1.8.2");
}

#[tokio::test]
async fn agent_once_propagates_sampled_metrics_and_hardware_in_heartbeat() {
    let temp = tempfile::tempdir().expect("temp data root");
    let mock_state = MockControlState::default();
    let control_url = spawn_mock_control(mock_state.clone()).await;

    let node_id = Uuid::new_v4();
    let hardware = NodeHardware {
        cpu_model: Some("AMD EPYC 9654".to_owned()),
        physical_cores: Some(16),
        kernel_version: Some("6.8.0".to_owned()),
        os_pretty_name: Some("Debian GNU/Linux 12 (bookworm)".to_owned()),
        swap_total_bytes: Some(2 * 1024 * 1024 * 1024),
        disks: vec![NodeDisk {
            mount: "/".to_owned(),
            device: Some("/dev/sda1".to_owned()),
            total_bytes: 500_000_000_000,
            available_bytes: 250_000_000_000,
        }],
        gpus: vec![NodeGpu {
            index: 0,
            name: "NVIDIA RTX 4090".to_owned(),
            vendor: Some("NVIDIA".to_owned()),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            driver_version: Some("550.54.14".to_owned()),
        }],
    };
    let sample = NodeMetricSample {
        sampled_at: Utc::now(),
        cpu_percent: 42.5,
        load1: 1.75,
        memory_used_bytes: 8 * 1024 * 1024 * 1024,
        memory_total_bytes: 16 * 1024 * 1024 * 1024,
        swap_used_bytes: 128 * 1024 * 1024,
        swap_total_bytes: 2 * 1024 * 1024 * 1024,
        disk_used_bytes: 250_000_000_000,
        disk_total_bytes: 500_000_000_000,
        gpus: vec![NodeGpuMetric {
            index: 0,
            utilization_percent: Some(80.0),
            memory_used_bytes: Some(12 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            temperature_c: Some(67.0),
        }],
    };

    let platform = Arc::new(
        FakePlatform::with_containers(Vec::new())
            .with_facts(HostFacts {
                hostname: "metrics-node".to_owned(),
                cpu_count: 32,
                memory_total_bytes: 16 * 1024 * 1024 * 1024,
                disk_available_bytes: Some(250_000_000_000),
                hardware: hardware.clone(),
            })
            .with_metrics(Some(sample.clone())),
    );

    let config = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "metrics-token".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "metrics-node-1".to_owned(),
        podman_socket: None,
        data_root: temp.path().join("instances"),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
        once: true,
    };

    let client = no_proxy_client(&control_url, &config.agent_token);
    run_agent(platform, config, client, std::future::pending())
        .await
        .expect("agent --once succeeds with metrics sample");

    let captured = mock_state
        .captured_heartbeats
        .lock()
        .expect("lock captured heartbeats")
        .clone();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].heartbeat.node.hardware, hardware);
    assert_eq!(captured[0].heartbeat.metrics, Some(sample));
}

#[tokio::test]
async fn agent_once_sends_per_node_hmac_headers_when_secret_set_and_falls_back_to_bearer() {
    let temp = tempfile::tempdir().expect("temp data root");
    let data_root = temp.path().join("instances");
    let node_id = Uuid::new_v4();
    let instance_id = InstanceId::deterministic(node_id, "hermes-hmac");

    let mock_state = MockControlState::default();
    mock_state
        .queued_jobs
        .lock()
        .expect("lock queued jobs")
        .push(AgentJob {
            id: "job-hmac-stop".to_owned(),
            kind: JobKind::StopInstance,
            node_id,
            instance_id: Some(instance_id.as_str().to_owned()),
            payload_json: serde_json::to_string(&InstanceActionJobPayload {
                instance_id: instance_id.clone(),
                name: "hermes-hmac".to_owned(),
                host_port: None,
                data_dir: None,
                delete_data: false,
            })
            .expect("serialize stop payload"),
        });

    let control_url = spawn_mock_control(mock_state.clone()).await;
    let platform = Arc::new(FakePlatform::with_containers(vec![RuntimeContainer {
        id: "cid-hmac".to_owned(),
        name: "hermes-hmac".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: "running".to_owned(),
        status_text: Some("Up 1m".to_owned()),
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
        restart_count: None,
        version: None,
        image_digest: None,
        image_created_at: None,
    }]));

    let secret = "bpa_per_node_integration_secret_value";
    let config_per_node = AgentConfig {
        control_url: control_url.clone(),
        agent_token: "legacy-ignored-when-secret-set".to_owned(),
        agent_secret: Some(secret.to_owned()),
        node_id,
        node_name: "hmac-node-1".to_owned(),
        podman_socket: None,
        data_root: data_root.clone(),
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
        once: true,
    };

    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("build reqwest client");
    let client_per_node = HeartbeatClient::with_client_from_config(http.clone(), &config_per_node)
        .expect("build per-node client from config");

    run_agent(
        platform.clone(),
        config_per_node,
        client_per_node,
        std::future::pending(),
    )
    .await
    .expect("per-node signed heartbeat + job result succeed");

    let hbs = mock_state
        .captured_heartbeats
        .lock()
        .expect("lock heartbeats")
        .clone();
    assert_eq!(hbs.len(), 1);
    assert!(
        hbs[0].auth_header.is_none(),
        "per-node mode must not send legacy Authorization Bearer header"
    );
    assert_eq!(
        hbs[0].node_header.as_deref(),
        Some(node_id.to_string().as_str())
    );
    let hb_ts = hbs[0]
        .timestamp_header
        .as_deref()
        .expect("X-Backplane-Timestamp present");
    let hb_nonce = hbs[0]
        .nonce_header
        .as_deref()
        .expect("X-Backplane-Nonce present");
    let hb_sig = hbs[0]
        .signature_header
        .as_deref()
        .expect("X-Backplane-Signature present");
    let expected_hb_sig = sign_agent_request(
        secret,
        "POST",
        "/api/v1/agents/heartbeat",
        hb_ts,
        hb_nonce,
        &hbs[0].raw_body,
    );
    assert_eq!(hb_sig, expected_hb_sig);

    let results = mock_state
        .captured_results
        .lock()
        .expect("lock results")
        .clone();
    assert_eq!(results.len(), 1);
    assert!(results[0].auth_header.is_none());
    assert_eq!(
        results[0].node_header.as_deref(),
        Some(node_id.to_string().as_str())
    );
    let res_ts = results[0]
        .timestamp_header
        .as_deref()
        .expect("result timestamp present");
    let res_nonce = results[0]
        .nonce_header
        .as_deref()
        .expect("result nonce present");
    let res_sig = results[0]
        .signature_header
        .as_deref()
        .expect("result signature present");
    assert_ne!(
        hb_nonce, res_nonce,
        "distinct requests must use fresh nonces"
    );
    let expected_res_sig = sign_agent_request(
        secret,
        "POST",
        "/api/v1/agents/jobs/job-hmac-stop/result",
        res_ts,
        res_nonce,
        &results[0].raw_body,
    );
    assert_eq!(res_sig, expected_res_sig);

    // When agent_secret is None, HeartbeatClient::with_client_from_config falls back to legacy Bearer.
    let config_legacy = AgentConfig {
        control_url,
        agent_token: "legacy-fallback-token".to_owned(),
        agent_secret: None,
        node_id,
        node_name: "hmac-node-1".to_owned(),
        podman_socket: None,
        data_root,
        archive_root: None,
        interval_secs: 10,
        ready_timeout_secs: 2,
        once: true,
    };
    let client_legacy = HeartbeatClient::with_client_from_config(http, &config_legacy)
        .expect("build legacy client from config");
    run_agent(
        platform,
        config_legacy,
        client_legacy,
        std::future::pending(),
    )
    .await
    .expect("legacy fallback heartbeat succeeds");

    let hbs_after = mock_state
        .captured_heartbeats
        .lock()
        .expect("lock heartbeats")
        .clone();
    assert_eq!(hbs_after.len(), 2);
    assert_eq!(
        hbs_after[1].auth_header.as_deref(),
        Some("Bearer legacy-fallback-token")
    );
    assert!(hbs_after[1].node_header.is_none());
    assert!(hbs_after[1].signature_header.is_none());
}
