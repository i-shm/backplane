//! Integration tests for control-plane HTTP routes, auth, fleet staleness, lifecycle APIs, and OpenAPI export.

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use backplane_control::config::AuthConfig;
use backplane_control::db::Store;
use backplane_control::{AppState, build_router};
use backplane_domain::{
    AgentHeartbeat, ApiErrorBody, CreateInstanceRequest, CreateInstanceResponse, FleetSnapshot,
    HealthStatus, HeartbeatAck, InstanceAction, InstanceActionJobPayload, InstanceActionRequest,
    InstanceActionResponse, InstanceId, InstanceState, JobKind, JobResultRequest, JobResultStatus,
    JobStatus, JobSummary, NodeFacts, NodeStatus, OkResponse, OsFamily, PlatformCapabilities,
    ReportedInstance, RuntimeKind, SupportTier,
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

    for path in ["/api/v1/fleet", "/api/v1/openapi.json", "/api/v1/jobs/j1"] {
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
    assert!(paths.contains_key("/api/v1/instances"));
    assert!(paths.contains_key("/api/v1/instances/{id}/actions"));
    assert!(paths.contains_key("/api/v1/jobs/{id}"));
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
        data_dir: None,
        memory_bytes: Some(2 * 1024 * 1024 * 1024),
        cpus: Some(1.5),
        shm_bytes: Some(64 * 1024 * 1024),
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
