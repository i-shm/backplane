//! Integration tests for control-plane HTTP routes, auth, fleet staleness, lifecycle APIs, and OpenAPI export.

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use backplane_control::config::AuthConfig;
use backplane_control::db::Store;
use backplane_control::{AppState, build_router};
use backplane_domain::{
    AgentHeartbeat, ApiErrorBody, ApplyInstanceResourcesResponse, ArchiveArtifactResult,
    CreateInstanceRequest, CreateInstanceResponse, DesktopStatus, FleetSnapshot, HealthStatus,
    HeartbeatAck, InstanceAction, InstanceActionJobPayload, InstanceActionRequest,
    InstanceActionResponse, InstanceId, InstanceProfile, InstanceState, JobKind, JobResultRequest,
    JobResultStatus, JobStatus, JobSummary, NodeDisk, NodeFacts, NodeGpu, NodeGpuMetric,
    NodeHardware, NodeMetricSample, NodeMetricsResponse, NodeStatus, OkResponse, OsFamily,
    PlatformCapabilities, RemoveInstanceRequest, RemoveInstanceResponse, RemoveMode,
    ReportedInstance, RuntimeKind, SupportTier, UpdateInstanceJobPayload, UpdateInstanceRequest,
    UpdateInstanceResourcesRequest, UpdateInstanceResourcesResponse, UpdateInstanceResponse,
    UpdateResourcesJobPayload,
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
    let archive_root = dir.path().join("archives");
    let url = format!("sqlite://{}", db_path.display());
    let store = Store::connect(&url).await.expect("connect sqlite");
    let state = AppState::new(store, test_auth()).with_archive_root(archive_root);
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
            hardware: NodeHardware::default(),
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
            version: None,
            image_digest: None,
            image_created_at: None,
            profile: None,
            desktop_status: None,
        }],
        metrics: None,
    }
}

#[tokio::test]
async fn healthz_is_public() {
    let (_dir, _state, app) = test_app().await;

    let response = app
        .clone()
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

    // Only exact `GET /healthz` is exempted from console Basic auth.
    for (method, path) in [("POST", "/healthz"), ("GET", "/healthz/extra")] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("call router");
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "method={method} path={path}"
        );
        assert_eq!(
            resp.headers()
                .get(header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok()),
            Some("Basic realm=\"Backplane\""),
            "method={method} path={path}"
        );
    }
}

#[tokio::test]
async fn fleet_and_openapi_require_basic_auth() {
    let (_dir, _state, app) = test_app().await;

    for path in [
        "/api/v1/fleet",
        "/api/v1/openapi.json",
        "/api/v1/jobs/j1",
        "/api/v1/jobs/j1/artifact",
    ] {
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
                .get(header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok()),
            Some("Basic realm=\"Backplane\""),
            "path={path}"
        );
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
}

#[tokio::test]
async fn heartbeat_requires_bearer_and_populates_fleet_with_platform() {
    let (_dir, _state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let hb = sample_heartbeat(node_id, "node-api-1");
    let payload = serde_json::to_vec(&hb).expect("serialize heartbeat");

    // Missing Bearer token -> 401 JSON with Bearer challenge (not blocked by console Basic auth).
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
    assert_eq!(
        unauth
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok()),
        Some("Bearer realm=\"Backplane\"")
    );

    // Valid Bearer token -> 202 Accepted with empty jobs list.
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
    let ack: HeartbeatAck =
        serde_json::from_slice(&body_bytes(accepted).await).expect("parse HeartbeatAck");
    assert!(ack.ok);
    assert!(ack.jobs.is_empty());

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
    assert!(!snapshot.instances[0].managed);
}

#[tokio::test]
async fn lifecycle_create_heartbeat_claim_result_and_actions_flow() {
    let (_dir, _state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let admin_auth = basic_header("admin-user", "admin-pass-123");
    let hb = sample_heartbeat(node_id, "node-life-1");

    // 1. Register node via initial heartbeat (contains unmanaged hermes-one).
    let init_hb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("initial heartbeat");
    assert_eq!(init_hb.status(), StatusCode::ACCEPTED);

    // 2. Unauthenticated POST /api/v1/instances rejected with 401.
    let create_req = CreateInstanceRequest {
        name: "hermes-pilot".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        host_port: 19140,
        profile: InstanceProfile::Headless,
        public_url: None,
        webapp_username: None,
        provision_webapp: true,
        data_dir: None,
        memory_bytes: Some(2 * 1024 * 1024 * 1024),
        cpus: Some(1.5),
        shm_bytes: Some(64 * 1024 * 1024),
        pids_limit: Some(256),
        disk_bytes: None,
        env: BTreeMap::from([("HERMES_ENV".to_owned(), "test".to_owned())]),
    };
    let create_bytes = serde_json::to_vec(&create_req).expect("encode create req");

    let unauth_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(create_bytes.clone()))
                .expect("build request"),
        )
        .await
        .expect("unauth create");
    assert_eq!(unauth_create.status(), StatusCode::UNAUTHORIZED);

    // 3. Authenticated POST /api/v1/instances returns 201 + {instance, job}.
    let created_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(create_bytes.clone()))
                .expect("build request"),
        )
        .await
        .expect("create instance");
    assert_eq!(created_resp.status(), StatusCode::CREATED);
    let created: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(created_resp).await).expect("parse create response");
    assert!(created.instance.managed);
    assert_eq!(created.instance.revision, 1);
    assert_eq!(created.job.kind, JobKind::CreateInstance);
    assert_eq!(created.job.status, JobStatus::Pending);

    // 4. Deterministic fallback idempotency key returns identical job on replay.
    let replay_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(create_bytes))
                .expect("build request"),
        )
        .await
        .expect("replay create");
    assert_eq!(replay_resp.status(), StatusCode::CREATED);
    let replayed: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(replay_resp).await).expect("parse replay response");
    assert_eq!(replayed.job.id, created.job.id);

    // 5. Heartbeat claims the pending create job once.
    let hb_claim = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim heartbeat");
    assert_eq!(hb_claim.status(), StatusCode::ACCEPTED);
    let ack: HeartbeatAck = serde_json::from_slice(&body_bytes(hb_claim).await).expect("parse ack");
    assert_eq!(ack.jobs.len(), 1);
    assert_eq!(ack.jobs[0].id, created.job.id);
    assert_eq!(ack.jobs[0].kind, JobKind::CreateInstance);

    // Second heartbeat receives empty jobs.
    let hb_empty = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("empty heartbeat");
    let ack_empty: HeartbeatAck =
        serde_json::from_slice(&body_bytes(hb_empty).await).expect("parse empty ack");
    assert!(ack_empty.jobs.is_empty());

    // 6. GET /api/v1/jobs/{id} reports running with attempts == 1.
    let job_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/jobs/{}", created.job.id))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("get job");
    assert_eq!(job_resp.status(), StatusCode::OK);
    let running_job: JobSummary =
        serde_json::from_slice(&body_bytes(job_resp).await).expect("parse job");
    assert_eq!(running_job.status, JobStatus::Running);
    assert_eq!(running_job.attempts, 1);

    // 7. Job result requires Bearer auth and matching node_id.
    let result_path = format!("/api/v1/agents/jobs/{}/result", created.job.id);
    let wrong_node_body = serde_json::to_vec(&JobResultRequest {
        node_id: Uuid::new_v4(),
        status: JobResultStatus::Succeeded,
        result: None,
        error: None,
    })
    .expect("encode wrong node result");

    let unauth_result = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&result_path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(wrong_node_body.clone()))
                .expect("build request"),
        )
        .await
        .expect("unauth result");
    assert_eq!(unauth_result.status(), StatusCode::UNAUTHORIZED);

    let mismatch_result = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&result_path)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(wrong_node_body))
                .expect("build request"),
        )
        .await
        .expect("mismatch result");
    assert_eq!(mismatch_result.status(), StatusCode::CONFLICT);

    let ok_result_body = serde_json::to_vec(&JobResultRequest {
        node_id,
        status: JobResultStatus::Succeeded,
        result: Some(serde_json::json!({"container_id": "cid-pilot"})),
        error: None,
    })
    .expect("encode ok result");
    let ok_result = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&result_path)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(ok_result_body))
                .expect("build request"),
        )
        .await
        .expect("ok result");
    assert_eq!(ok_result.status(), StatusCode::OK);
    let done_job: JobSummary =
        serde_json::from_slice(&body_bytes(ok_result).await).expect("parse done job");
    assert_eq!(done_job.status, JobStatus::Succeeded);

    // 8. Fleet shows managed hermes-pilot with desired_state = running and unmanaged hermes-one.
    let fleet_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("get fleet");
    let fleet: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_resp).await).expect("parse fleet");
    let pilot = fleet
        .instances
        .iter()
        .find(|i| i.name == "hermes-pilot")
        .expect("pilot in fleet");
    assert!(pilot.managed);
    assert_eq!(pilot.desired_state.as_deref(), Some("running"));
    assert_eq!(pilot.state, InstanceState::Running);
    assert_eq!(pilot.revision, 1);
    assert_eq!(pilot.last_job_id.as_deref(), Some(created.job.id.as_str()));

    // 9. Action against unmanaged hermes-one rejected with 409 Conflict; missing returns 404.
    let unmanaged_id = InstanceId::deterministic(node_id, "hermes-one");
    let unmanaged_act = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{unmanaged_id}/actions"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&InstanceActionRequest {
                        action: InstanceAction::Stop,
                    })
                    .expect("encode action"),
                ))
                .expect("build request"),
        )
        .await
        .expect("unmanaged action");
    assert_eq!(unmanaged_act.status(), StatusCode::CONFLICT);
    let unmanaged_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(unmanaged_act).await).expect("parse err");
    assert_eq!(unmanaged_err.error.code, "instance_unmanaged");

    let missing_act = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances/missing:nope/actions")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&InstanceActionRequest {
                        action: InstanceAction::Stop,
                    })
                    .expect("encode action"),
                ))
                .expect("build request"),
        )
        .await
        .expect("missing action");
    assert_eq!(missing_act.status(), StatusCode::NOT_FOUND);

    // 10. Execute stop, start, restart, and delete actions through the full API loop.
    for (action, expected_kind, expected_state) in [
        (
            InstanceAction::Stop,
            JobKind::StopInstance,
            Some(InstanceState::Stopped),
        ),
        (
            InstanceAction::Start,
            JobKind::StartInstance,
            Some(InstanceState::Running),
        ),
        (
            InstanceAction::Restart,
            JobKind::RestartInstance,
            Some(InstanceState::Running),
        ),
        (InstanceAction::Delete, JobKind::DeleteInstance, None),
    ] {
        let act_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/instances/{}/actions", created.instance.id))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &admin_auth)
                    .header("Idempotency-Key", format!("idem-{}", action.as_str()))
                    .body(Body::from(
                        serde_json::to_vec(&InstanceActionRequest { action })
                            .expect("encode action"),
                    ))
                    .expect("build request"),
            )
            .await
            .expect("enqueue action");
        assert_eq!(act_resp.status(), StatusCode::ACCEPTED);
        let act_body: InstanceActionResponse =
            serde_json::from_slice(&body_bytes(act_resp).await).expect("parse action resp");
        assert_eq!(act_body.job.kind, expected_kind);

        // Claim via heartbeat.
        let claim_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/agents/heartbeat")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                    .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                    .expect("build request"),
            )
            .await
            .expect("claim action");
        let claim_ack: HeartbeatAck =
            serde_json::from_slice(&body_bytes(claim_resp).await).expect("parse claim ack");
        assert_eq!(claim_ack.jobs.len(), 1);
        assert_eq!(claim_ack.jobs[0].id, act_body.job.id);
        let action_payload: InstanceActionJobPayload =
            serde_json::from_str(&claim_ack.jobs[0].payload_json)
                .expect("decode claimed action payload");
        assert_eq!(action_payload.name, "hermes-pilot");
        assert_eq!(action_payload.host_port, Some(19140));

        // Report success.
        let done_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/agents/jobs/{}/result", act_body.job.id))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                    .body(Body::from(
                        serde_json::to_vec(&JobResultRequest {
                            node_id,
                            status: JobResultStatus::Succeeded,
                            result: None,
                            error: None,
                        })
                        .expect("encode result"),
                    ))
                    .expect("build request"),
            )
            .await
            .expect("complete action");
        assert_eq!(done_resp.status(), StatusCode::OK);

        // Check fleet state.
        let check_fleet = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/fleet")
                    .header(header::AUTHORIZATION, &admin_auth)
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("fleet check");
        let snap: FleetSnapshot =
            serde_json::from_slice(&body_bytes(check_fleet).await).expect("parse fleet");
        let found = snap.instances.iter().find(|i| i.name == "hermes-pilot");
        match expected_state {
            Some(state) => {
                let inst = found.expect("pilot should still be in fleet");
                assert_eq!(inst.state, state);
            }
            None => {
                assert!(found.is_none(), "deleted pilot should be hidden from fleet");
            }
        }
    }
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

    // Unknown non-agent `/api/*` paths are gated by the global console Basic auth layer first so
    // unauthenticated callers cannot probe API paths; once authenticated, they return JSON 404.
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/does-not-exist")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");

    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        unauth
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok()),
        Some("Basic realm=\"Backplane\"")
    );
    assert_eq!(
        unauth
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let unauth_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(unauth).await).expect("parse ApiErrorBody");
    assert_eq!(unauth_err.error.code, "unauthorized");

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/does-not-exist")
                .header(
                    header::AUTHORIZATION,
                    basic_header("admin-user", "admin-pass-123"),
                )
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
    assert_eq!(
        resp.headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(resp).await).expect("parse ApiErrorBody");
    assert_eq!(err.error.code, "not_found");
}

#[tokio::test]
async fn remove_export_archive_and_artifact_download_flow() {
    let (_dir, state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let admin_auth = basic_header("admin-user", "admin-pass-123");
    let mut hb = sample_heartbeat(node_id, "node-export-api");

    // Seed node with unmanaged hermes-one.
    let init_hb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("seed heartbeat");
    assert_eq!(init_hb.status(), StatusCode::ACCEPTED);

    // Reject unmanaged instance on /remove with 409 Conflict.
    let unmanaged_id = InstanceId::deterministic(node_id, "hermes-one");
    let unm_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{unmanaged_id}/remove"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&RemoveInstanceRequest {
                        mode: RemoveMode::Export,
                        delete_data: false,
                    })
                    .expect("encode remove"),
                ))
                .expect("build request"),
        )
        .await
        .expect("unmanaged remove");
    assert_eq!(unm_resp.status(), StatusCode::CONFLICT);
    let unm_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(unm_resp).await).expect("parse err");
    assert_eq!(unm_err.error.code, "instance_unmanaged");

    // Create and complete managed instance.
    let created_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&CreateInstanceRequest {
                        name: "hermes-zip".to_owned(),
                        node_id,
                        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
                        host_port: 19240,
                        profile: InstanceProfile::Headless,
                        public_url: None,
                        webapp_username: None,
                        provision_webapp: true,
                        data_dir: None,
                        memory_bytes: None,
                        cpus: None,
                        shm_bytes: None,
                        pids_limit: None,
                        disk_bytes: None,
                        env: BTreeMap::new(),
                    })
                    .expect("encode create"),
                ))
                .expect("build request"),
        )
        .await
        .expect("create instance");
    assert_eq!(created_resp.status(), StatusCode::CREATED);
    let created: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(created_resp).await).expect("parse create");

    let claim_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim create");
    assert_eq!(claim_create.status(), StatusCode::ACCEPTED);
    let done_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/agents/jobs/{}/result", created.job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({"container_id": "cid-zip"})),
                        error: None,
                    })
                    .expect("encode result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete create");
    let done_create_ok = done_create.status();
    assert_eq!(done_create_ok, StatusCode::OK);

    // Next heartbeat reports the newly managed instance (as the real agent would).
    hb.instances.push(ReportedInstance {
        name: "hermes-zip".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
        state: InstanceState::Running,
        status_text: Some("Up 1m (healthy)".to_owned()),
        health: HealthStatus::Healthy,
        ports: Vec::new(),
        url: Some("https://zip.example.com".to_owned()),
        version: None,
        image_digest: None,
        image_created_at: None,
        profile: None,
        desktop_status: None,
    });

    // Wrong job kind on /artifact returns 400 Bad Request.
    let wrong_kind = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/jobs/{}/artifact", created.job.id))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("wrong kind artifact");
    assert_eq!(wrong_kind.status(), StatusCode::BAD_REQUEST);
    let wrong_kind_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(wrong_kind).await).expect("parse err");
    assert_eq!(wrong_kind_err.error.code, "invalid_job_kind");

    // Enqueue export job via POST /api/v1/instances/{id}/remove.
    let export_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{}/remove", created.instance.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .header("Idempotency-Key", "export-key-1")
                .body(Body::from(
                    serde_json::to_vec(&RemoveInstanceRequest {
                        mode: RemoveMode::Export,
                        delete_data: false,
                    })
                    .expect("encode export"),
                ))
                .expect("build request"),
        )
        .await
        .expect("enqueue export");
    assert_eq!(export_resp.status(), StatusCode::ACCEPTED);
    let export_body: RemoveInstanceResponse =
        serde_json::from_slice(&body_bytes(export_resp).await).expect("parse export resp");
    assert_eq!(export_body.job.kind, JobKind::ExportInstance);

    // Artifact before job succeeds returns 409 Conflict.
    let not_ready = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/jobs/{}/artifact", export_body.job.id))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("pending artifact");
    assert_eq!(not_ready.status(), StatusCode::CONFLICT);
    let not_ready_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(not_ready).await).expect("parse err");
    assert_eq!(not_ready_err.error.code, "job_not_succeeded");

    // Claim export job and write a ZIP artifact under archive_root.
    let claim_export = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim export");
    let export_ack: HeartbeatAck =
        serde_json::from_slice(&body_bytes(claim_export).await).expect("parse export ack");
    assert_eq!(export_ack.jobs.len(), 1);
    assert_eq!(export_ack.jobs[0].kind, JobKind::ExportInstance);

    std::fs::create_dir_all(&state.archive_root).expect("create archive root");
    let zip_name = "hermes-zip-20261229T120000Z-abcd1234.zip";
    let zip_path = state.archive_root.join(zip_name);
    let zip_bytes =
        b"PK\x05\x06\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
    std::fs::write(&zip_path, zip_bytes).expect("write dummy zip");
    let canonical_zip = std::fs::canonicalize(&zip_path).expect("canonical zip");

    let artifact_meta = ArchiveArtifactResult {
        archive_path: canonical_zip.display().to_string(),
        file_name: zip_name.to_owned(),
        size_bytes: u64::try_from(zip_bytes.len()).expect("len fits u64"),
        sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
        mode: RemoveMode::Export,
        partial: false,
        skipped_unreadable: 0,
    };

    let done_export = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/agents/jobs/{}/result", export_body.job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::to_value(&artifact_meta).expect("encode meta")),
                        error: None,
                    })
                    .expect("encode result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete export");
    assert_eq!(done_export.status(), StatusCode::OK);

    // Download artifact succeeds with application/zip + Content-Disposition + exact bytes.
    let download = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/jobs/{}/artifact", export_body.job.id))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("download artifact");
    assert_eq!(download.status(), StatusCode::OK);
    assert_eq!(
        download
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/zip")
    );
    assert_eq!(
        download
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok()),
        Some("attachment; filename=\"hermes-zip-20261229T120000Z-abcd1234.zip\"")
    );
    assert_eq!(body_bytes(download).await, zip_bytes);

    // Export leaves managed instance running in fleet.
    let fleet_after_export = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("fleet after export");
    let snap_export: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_after_export).await).expect("parse fleet");
    let inst = snap_export
        .instances
        .iter()
        .find(|i| i.name == "hermes-zip")
        .expect("exported instance remains in fleet");
    assert_eq!(inst.state, InstanceState::Running);

    // Archive job with path escape in result is rejected with 400 on /artifact and hides instance.
    let archive_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{}/remove", created.instance.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .header("Idempotency-Key", "archive-key-1")
                .body(Body::from(
                    serde_json::to_vec(&RemoveInstanceRequest {
                        mode: RemoveMode::Archive,
                        delete_data: true,
                    })
                    .expect("encode archive"),
                ))
                .expect("build request"),
        )
        .await
        .expect("enqueue archive");
    assert_eq!(archive_resp.status(), StatusCode::ACCEPTED);
    let archive_body: RemoveInstanceResponse =
        serde_json::from_slice(&body_bytes(archive_resp).await).expect("parse archive resp");
    assert_eq!(archive_body.job.kind, JobKind::ArchiveInstance);

    let claim_archive = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim archive");
    let archive_ack: HeartbeatAck =
        serde_json::from_slice(&body_bytes(claim_archive).await).expect("parse archive ack");
    let archive_payload: InstanceActionJobPayload =
        serde_json::from_str(&archive_ack.jobs[0].payload_json).expect("decode archive payload");
    assert!(archive_payload.delete_data);

    let outside_path = _dir.path().join("outside.zip");
    std::fs::write(&outside_path, b"not-allowed").expect("write outside");
    let done_archive = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/agents/jobs/{}/result",
                    archive_body.job.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({
                            "archive_path": outside_path.display().to_string(),
                            "file_name": "outside.zip",
                            "size_bytes": 11,
                            "sha256": "00",
                            "mode": "archive"
                        })),
                        error: None,
                    })
                    .expect("encode archive result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete archive");
    assert_eq!(done_archive.status(), StatusCode::OK);

    let escaped = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/jobs/{}/artifact", archive_body.job.id))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("escaped artifact");
    assert_eq!(escaped.status(), StatusCode::BAD_REQUEST);
    let escaped_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(escaped).await).expect("parse err");
    assert_eq!(escaped_err.error.code, "invalid_artifact_path");

    // Archived instance is hidden from fleet snapshot.
    let fleet_after_archive = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("fleet after archive");
    let snap_archive: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_after_archive).await).expect("parse fleet");
    assert!(
        snap_archive
            .instances
            .iter()
            .all(|i| i.name != "hermes-zip"),
        "archived instance must be hidden from fleet"
    );
}

#[tokio::test]
async fn phase3_profile_metadata_update_and_resources_endpoints() {
    let (_dir, _state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let admin_auth = basic_header("admin-user", "admin-pass-123");
    let mut hb = sample_heartbeat(node_id, "node-p3-api");

    // 1. Seed node via heartbeat.
    let init_hb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("seed heartbeat");
    assert_eq!(init_hb.status(), StatusCode::ACCEPTED);

    // 2. Create desktop-profile managed instance.
    let created_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&CreateInstanceRequest {
                        name: "hermes-desktop-1".to_owned(),
                        node_id,
                        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
                        host_port: 19310,
                        profile: InstanceProfile::Desktop,
                        public_url: None,
                        webapp_username: None,
                        provision_webapp: true,
                        data_dir: None,
                        memory_bytes: None,
                        cpus: None,
                        shm_bytes: None,
                        pids_limit: Some(600),
                        disk_bytes: Some(30 * 1024 * 1024 * 1024),
                        env: BTreeMap::new(),
                    })
                    .expect("encode create"),
                ))
                .expect("build request"),
        )
        .await
        .expect("create desktop instance");
    assert_eq!(created_resp.status(), StatusCode::CREATED);
    let created: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(created_resp).await).expect("parse create");
    assert_eq!(created.instance.profile, InstanceProfile::Desktop);

    // Claim and complete create job.
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim create");
    let done_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/agents/jobs/{}/result", created.job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({"container_id": "cid-desk-1"})),
                        error: None,
                    })
                    .expect("encode result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete create");
    assert_eq!(done_create.status(), StatusCode::OK);

    // Report runtime metadata in heartbeat.
    hb.instances.push(ReportedInstance {
        name: "hermes-desktop-1".to_owned(),
        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
        state: InstanceState::Running,
        status_text: Some("Up 2m".to_owned()),
        health: HealthStatus::Healthy,
        ports: Vec::new(),
        url: None,
        version: Some("1.4.2".to_owned()),
        image_digest: Some("sha256:abc123".to_owned()),
        image_created_at: Some("2026-12-25T00:00:00Z".to_owned()),
        profile: Some(InstanceProfile::Desktop),
        desktop_status: Some(DesktopStatus {
            available: true,
            computer_use_ready: false,
            display: Some(":99".to_owned()),
            detail: Some("desktop profile configured".to_owned()),
        }),
    });
    let meta_hb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("metadata heartbeat");
    assert_eq!(meta_hb.status(), StatusCode::ACCEPTED);

    // 3. PATCH /api/v1/instances/{id}/resources validates and updates spec revision.
    let bad_patch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!(
                    "/api/v1/instances/{}/resources",
                    created.instance.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceResourcesRequest::default())
                        .expect("encode empty patch"),
                ))
                .expect("build request"),
        )
        .await
        .expect("empty patch");
    assert_eq!(bad_patch.status(), StatusCode::BAD_REQUEST);

    let ok_patch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!(
                    "/api/v1/instances/{}/resources",
                    created.instance.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceResourcesRequest {
                        memory_bytes: Some(8 * 1024 * 1024 * 1024),
                        cpus: Some(4.0),
                        shm_bytes: Some(1024 * 1024 * 1024),
                        pids_limit: Some(1024),
                        disk_bytes: None,
                    })
                    .expect("encode valid patch"),
                ))
                .expect("build request"),
        )
        .await
        .expect("valid patch");
    assert_eq!(ok_patch.status(), StatusCode::OK);
    let patch_body: UpdateInstanceResourcesResponse =
        serde_json::from_slice(&body_bytes(ok_patch).await).expect("parse patch resp");
    assert_eq!(patch_body.instance.revision, 2);
    assert!(patch_body.applies_on_next_recreate);
    assert_eq!(patch_body.resources.pids_limit, Some(1024));
    assert_eq!(
        patch_body.resources.memory_bytes,
        Some(8 * 1024 * 1024 * 1024)
    );

    // 4. POST /api/v1/instances/{id}/update rejects bad image, rejects unmanaged, enqueues managed.
    let bad_img = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{}/update", created.instance.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceRequest {
                        image: "   ".to_owned(),
                    })
                    .expect("encode bad update"),
                ))
                .expect("build request"),
        )
        .await
        .expect("bad image update");
    assert_eq!(bad_img.status(), StatusCode::BAD_REQUEST);

    let unm_id = InstanceId::deterministic(node_id, "hermes-one");
    let unm_upd = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{unm_id}/update"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceRequest {
                        image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
                    })
                    .expect("encode unm update"),
                ))
                .expect("build request"),
        )
        .await
        .expect("unmanaged update");
    assert_eq!(unm_upd.status(), StatusCode::CONFLICT);

    let upd_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{}/update", created.instance.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .header("Idempotency-Key", "upd-api-1")
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceRequest {
                        image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
                    })
                    .expect("encode update"),
                ))
                .expect("build request"),
        )
        .await
        .expect("enqueue update");
    assert_eq!(upd_resp.status(), StatusCode::ACCEPTED);
    let upd_body: UpdateInstanceResponse =
        serde_json::from_slice(&body_bytes(upd_resp).await).expect("parse update resp");
    assert_eq!(upd_body.job.kind, JobKind::UpdateInstance);

    // Claim update job and assert patched resources are carried in payload.
    let claim_upd = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim update");
    let upd_ack: HeartbeatAck =
        serde_json::from_slice(&body_bytes(claim_upd).await).expect("parse update ack");
    assert_eq!(upd_ack.jobs.len(), 1);
    assert_eq!(upd_ack.jobs[0].kind, JobKind::UpdateInstance);
    let upd_payload: UpdateInstanceJobPayload =
        serde_json::from_str(&upd_ack.jobs[0].payload_json).expect("decode update payload");
    assert_eq!(upd_payload.new_spec.pids_limit, Some(1024));
    assert_eq!(upd_payload.new_spec.profile, InstanceProfile::Desktop);
    assert_eq!(upd_payload.target_revision, 3);

    // Complete update job successfully -> fleet exposes updated image, revision 3, refreshed metadata.
    let done_upd = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/agents/jobs/{}/result", upd_body.job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({
                            "action": "update",
                            "image": "ghcr.io/hermes/hermes-desktop:v2",
                            "version": "2.0.1",
                            "image_digest": "sha256:def456"
                        })),
                        error: None,
                    })
                    .expect("encode update result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete update");
    assert_eq!(done_upd.status(), StatusCode::OK);

    let fleet_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("get fleet");
    let fleet: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_resp).await).expect("parse fleet");
    let desk = fleet
        .instances
        .iter()
        .find(|i| i.name == "hermes-desktop-1")
        .expect("desktop instance in fleet");
    assert_eq!(desk.image, "ghcr.io/hermes/hermes-desktop:v2");
    assert_eq!(desk.revision, 3);
    assert_eq!(desk.profile, InstanceProfile::Desktop);
    assert_eq!(desk.version.as_deref(), Some("2.0.1"));
    assert_eq!(desk.image_digest.as_deref(), Some("sha256:def456"));
    assert!(
        desk.desktop_status
            .as_ref()
            .is_some_and(|d| d.available && !d.computer_use_ready)
    );
}

#[tokio::test]
async fn create_defaults_to_desktop_provisions_webapp_and_live_resources_apply_endpoint() {
    let (_dir, _state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let admin_auth = basic_header("admin-user", "admin-pass-123");
    let hb = sample_heartbeat(node_id, "node-gap-api");

    let init_hb = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("seed heartbeat");
    assert_eq!(init_hb.status(), StatusCode::ACCEPTED);

    // Invalid public_url rejected with 400.
    let bad_url_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(
                    serde_json::json!({
                        "name": "hermes-bad-url",
                        "node_id": node_id,
                        "image": "ghcr.io/hermes/hermes-desktop:v1",
                        "host_port": 19330,
                        "public_url": "ftp://invalid.example.com"
                    })
                    .to_string(),
                ))
                .expect("build request"),
        )
        .await
        .expect("bad url create");
    assert_eq!(bad_url_resp.status(), StatusCode::BAD_REQUEST);

    // Omitting profile defaults to desktop; webapp credentials returned once on initial create.
    let create_body = serde_json::json!({
        "name": "hermes-default-desk",
        "node_id": node_id,
        "image": "ghcr.io/hermes/hermes-desktop:v1",
        "host_port": 19331,
        "public_url": "https://desk.example.com",
        "webapp_username": "ops"
    })
    .to_string();

    let created_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(create_body.clone()))
                .expect("build request"),
        )
        .await
        .expect("create default desktop");
    assert_eq!(created_resp.status(), StatusCode::CREATED);
    let created: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(created_resp).await).expect("parse create");
    assert_eq!(created.instance.profile, InstanceProfile::Desktop);
    assert_eq!(
        created.instance.url.as_deref(),
        Some("https://desk.example.com")
    );
    let webapp = created
        .webapp
        .as_ref()
        .expect("one-time webapp credentials returned on initial create");
    assert_eq!(webapp.username, "ops");
    assert!(webapp.password.len() >= 24);
    assert_eq!(webapp.url.as_deref(), Some("https://desk.example.com"));

    // Idempotent replay omits webapp credentials.
    let replay_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::from(create_body))
                .expect("build request"),
        )
        .await
        .expect("replay create");
    assert_eq!(replay_resp.status(), StatusCode::CREATED);
    let replay_raw = body_bytes(replay_resp).await;
    let replay_json: serde_json::Value =
        serde_json::from_slice(&replay_raw).expect("parse replay json");
    assert!(
        replay_json.get("webapp").is_none(),
        "webapp field must be omitted on replay"
    );

    // Claim and complete create job.
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim create");
    let done_create = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/agents/jobs/{}/result", created.job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({
                            "container_id": "cid-desk",
                            "webapp_provisioned": true,
                            "webapp_username": "ops"
                        })),
                        error: None,
                    })
                    .expect("encode create result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete create");
    assert_eq!(done_create.status(), StatusCode::OK);

    // Unauthenticated POST /resources/apply rejected with 401.
    let unauth_apply = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/instances/{}/resources/apply",
                    created.instance.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceResourcesRequest {
                        memory_bytes: Some(6 * 1024 * 1024 * 1024),
                        ..Default::default()
                    })
                    .expect("encode apply"),
                ))
                .expect("build request"),
        )
        .await
        .expect("unauth apply");
    assert_eq!(unauth_apply.status(), StatusCode::UNAUTHORIZED);

    // Authenticated POST /resources/apply enqueues UpdateResources job and supports idempotency.
    let apply_body = serde_json::to_vec(&UpdateInstanceResourcesRequest {
        memory_bytes: Some(6 * 1024 * 1024 * 1024),
        cpus: Some(3.0),
        shm_bytes: None,
        pids_limit: Some(1024),
        disk_bytes: None,
    })
    .expect("encode apply");

    let apply_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/instances/{}/resources/apply",
                    created.instance.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .header("Idempotency-Key", "apply-api-1")
                .body(Body::from(apply_body.clone()))
                .expect("build request"),
        )
        .await
        .expect("apply resources");
    assert_eq!(apply_resp.status(), StatusCode::ACCEPTED);
    let apply_parsed: ApplyInstanceResourcesResponse =
        serde_json::from_slice(&body_bytes(apply_resp).await).expect("parse apply resp");
    assert_eq!(apply_parsed.job.kind, JobKind::UpdateResources);

    let apply_replay = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/instances/{}/resources/apply",
                    created.instance.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &admin_auth)
                .header("Idempotency-Key", "apply-api-1")
                .body(Body::from(apply_body))
                .expect("build request"),
        )
        .await
        .expect("replay apply resources");
    assert_eq!(apply_replay.status(), StatusCode::ACCEPTED);
    let apply_replay_parsed: ApplyInstanceResourcesResponse =
        serde_json::from_slice(&body_bytes(apply_replay).await).expect("parse apply replay");
    assert_eq!(apply_replay_parsed.job.id, apply_parsed.job.id);

    let claim_apply = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build request"),
        )
        .await
        .expect("claim apply");
    let apply_ack: HeartbeatAck =
        serde_json::from_slice(&body_bytes(claim_apply).await).expect("parse apply ack");
    assert_eq!(apply_ack.jobs.len(), 1);
    assert_eq!(apply_ack.jobs[0].kind, JobKind::UpdateResources);
    let apply_payload: UpdateResourcesJobPayload =
        serde_json::from_str(&apply_ack.jobs[0].payload_json).expect("decode apply payload");
    assert_eq!(apply_payload.memory_bytes, Some(6 * 1024 * 1024 * 1024));
    assert_eq!(apply_payload.cpus, Some(3.0));
    assert_eq!(apply_payload.pids_limit, Some(1024));
    assert_eq!(apply_payload.target_revision, 2);

    // Complete apply -> revision advances to 2 in fleet.
    let done_apply = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/agents/jobs/{}/result",
                    apply_parsed.job.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({"action": "update_resources"})),
                        error: None,
                    })
                    .expect("encode apply result"),
                ))
                .expect("build request"),
        )
        .await
        .expect("complete apply");
    assert_eq!(done_apply.status(), StatusCode::OK);

    let fleet_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("get fleet");
    let fleet: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_resp).await).expect("parse fleet");
    let inst = fleet
        .instances
        .iter()
        .find(|i| i.name == "hermes-default-desk")
        .expect("instance present");
    assert_eq!(inst.revision, 2);
}

#[tokio::test]
async fn node_hardware_and_metrics_endpoint_validation_and_downsampling() {
    let (_dir, _state, app) = test_app().await;
    let node_id = Uuid::new_v4();
    let admin_auth = basic_header("admin-user", "admin-pass-123");

    // 1. Unauthenticated request returns 401 Basic challenge.
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/metrics"))
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Invalid UUID returns 400.
    let bad_uuid = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/nodes/not-a-uuid/metrics")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");
    assert_eq!(bad_uuid.status(), StatusCode::BAD_REQUEST);

    // 3. Unknown node returns 404.
    let missing_node = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/metrics?range=1h"))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");
    assert_eq!(missing_node.status(), StatusCode::NOT_FOUND);

    // 4. Send two heartbeats with hardware + metrics samples.
    let now = Utc::now();
    let mut hb1 = sample_heartbeat(node_id, "node-metrics-api");
    hb1.node.hardware = NodeHardware {
        cpu_model: Some("AMD EPYC 9554".to_owned()),
        physical_cores: Some(2),
        kernel_version: Some("6.8.0".to_owned()),
        os_pretty_name: Some("Ubuntu 24.04 LTS".to_owned()),
        swap_total_bytes: Some(2 * 1024 * 1024 * 1024),
        disks: vec![NodeDisk {
            mount: "/".to_owned(),
            device: Some("/dev/nvme0n1p2".to_owned()),
            total_bytes: 100_000_000_000,
            available_bytes: 60_000_000_000,
        }],
        gpus: vec![NodeGpu {
            index: 0,
            name: "NVIDIA L4".to_owned(),
            vendor: Some("NVIDIA".to_owned()),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            driver_version: Some("550.54.14".to_owned()),
        }],
    };
    hb1.metrics = Some(NodeMetricSample {
        sampled_at: now - Duration::minutes(10),
        cpu_percent: 25.0,
        load1: 0.8,
        memory_used_bytes: 2 * 1024 * 1024 * 1024,
        memory_total_bytes: 8 * 1024 * 1024 * 1024,
        swap_used_bytes: 0,
        swap_total_bytes: 2 * 1024 * 1024 * 1024,
        disk_used_bytes: 40_000_000_000,
        disk_total_bytes: 100_000_000_000,
        gpus: vec![NodeGpuMetric {
            index: 0,
            utilization_percent: Some(30.0),
            memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            temperature_c: Some(50.0),
        }],
    });

    let mut hb2 = hb1.clone();
    hb2.metrics = Some(NodeMetricSample {
        sampled_at: now - Duration::minutes(2),
        cpu_percent: 55.0,
        load1: 1.6,
        memory_used_bytes: 4 * 1024 * 1024 * 1024,
        memory_total_bytes: 8 * 1024 * 1024 * 1024,
        swap_used_bytes: 100,
        swap_total_bytes: 2 * 1024 * 1024 * 1024,
        disk_used_bytes: 41_000_000_000,
        disk_total_bytes: 100_000_000_000,
        gpus: vec![NodeGpuMetric {
            index: 0,
            utilization_percent: Some(70.0),
            memory_used_bytes: Some(8 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(24 * 1024 * 1024 * 1024),
            temperature_c: Some(62.0),
        }],
    });

    for hb in [&hb1, &hb2] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/agents/heartbeat")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, "Bearer agent-token-xyz")
                    .body(Body::from(serde_json::to_vec(hb).expect("encode hb")))
                    .expect("build request"),
            )
            .await
            .expect("post heartbeat");
        assert_eq!(resp.status(), StatusCode::ACCEPTED);
    }

    // 5. Invalid range returns 400 invalid_range.
    let bad_range = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/metrics?range=99d"))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("bad range");
    assert_eq!(bad_range.status(), StatusCode::BAD_REQUEST);
    let bad_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(bad_range).await).expect("parse err");
    assert_eq!(bad_err.error.code, "invalid_range");

    // 6. Default range (24h, bucket_seconds=300) and explicit 1h (bucket_seconds=60) succeed.
    let default_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/metrics"))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("default metrics");
    assert_eq!(default_resp.status(), StatusCode::OK);
    let metrics_24h: NodeMetricsResponse =
        serde_json::from_slice(&body_bytes(default_resp).await).expect("parse metrics 24h");
    assert_eq!(metrics_24h.node_id, node_id);
    assert_eq!(metrics_24h.range, "24h");
    assert_eq!(metrics_24h.bucket_seconds, 300);
    assert_eq!(metrics_24h.samples.len(), 2);

    let one_hour_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/metrics?range=1h"))
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("1h metrics");
    assert_eq!(one_hour_resp.status(), StatusCode::OK);
    let metrics_1h: NodeMetricsResponse =
        serde_json::from_slice(&body_bytes(one_hour_resp).await).expect("parse metrics 1h");
    assert_eq!(metrics_1h.range, "1h");
    assert_eq!(metrics_1h.bucket_seconds, 60);
    assert_eq!(metrics_1h.samples.len(), 2);

    // 7. Fleet exposes hardware and latest_metrics on NodeSummary.
    let fleet_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &admin_auth)
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("get fleet");
    let fleet: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_resp).await).expect("parse fleet");
    assert_eq!(fleet.nodes.len(), 1);
    assert_eq!(
        fleet.nodes[0].hardware.cpu_model.as_deref(),
        Some("AMD EPYC 9554")
    );
    assert_eq!(fleet.nodes[0].hardware.gpus.len(), 1);
    let latest = fleet.nodes[0]
        .latest_metrics
        .as_ref()
        .expect("latest metrics present");
    assert!((latest.cpu_percent - 55.0).abs() < 1e-6);
    assert_eq!(latest.gpus.len(), 1);
}
