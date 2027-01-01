//! Integration tests for Phase 2 per-node agent identity security:
//! - Owner-only credential lifecycle (`POST`/`GET`/`POST /rotate`/`DELETE /api/v1/nodes/{id}/credentials*`)
//! - One-time plaintext token return, SHA-256-only SQLite storage, and hidden secrets on list/audit
//! - Per-node HMAC-SHA256 verification (valid, missing, invalid, expired, replayed, revoked, rotated)
//! - Strict `node_id` binding on `/api/v1/agents/heartbeat` and `/api/v1/agents/jobs/{job_id}/result`
//! - Opt-out of legacy global Bearer token (`BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN=false`)

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use backplane_control::config::{AuthConfig, ConfiguredUser};
use backplane_control::db::Store;
use backplane_control::{AppState, build_router};
use backplane_domain::{
    AGENT_HEADER_NODE, AGENT_HEADER_NONCE, AGENT_HEADER_SIGNATURE, AGENT_HEADER_TIMESTAMP,
    AgentHeartbeat, ApiErrorBody, AuditLogResponse, AuditOutcome, CreateInstanceRequest,
    CreateInstanceResponse, FleetSnapshot, HealthStatus, HeartbeatAck, InstanceProfile,
    InstanceState, JobResultRequest, JobResultStatus, JobSummary, NodeCredentialIssuedResponse,
    NodeCredentialStatus, NodeCredentialsListResponse, NodeFacts, NodeHardware, OkResponse,
    OsFamily, PlatformCapabilities, ReportedInstance, RevokeNodeCredentialsResponse, Role,
    RuntimeKind, SupportTier, derive_agent_secret_hash, sign_agent_request,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

fn test_auth() -> AuthConfig {
    AuthConfig {
        admin_user: "owner-admin".to_owned(),
        admin_password: "owner-password-123".to_owned(),
        agent_token: "legacy-agent-token-xyz".to_owned(),
    }
}

fn test_users() -> Vec<ConfiguredUser> {
    vec![
        ConfiguredUser {
            username: "op-user".to_owned(),
            password: "op-password-123".to_owned(),
            role: Role::Operator,
        },
        ConfiguredUser {
            username: "viewer-user".to_owned(),
            password: "viewer-password-123".to_owned(),
            role: Role::Viewer,
        },
        ConfiguredUser {
            username: "support-user".to_owned(),
            password: "support-password-123".to_owned(),
            role: Role::Support,
        },
    ]
}

fn basic_header(user: &str, pass: &str) -> String {
    format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))
}

async fn test_app(allow_legacy_agent_token: bool) -> (TempDir, AppState, axum::Router) {
    let dir = tempfile::tempdir().expect("create temp dir");
    let db_path = dir.path().join("agent-identity-test.db");
    let url = format!("sqlite://{}", db_path.display());
    let store = Store::connect(&url).await.expect("connect sqlite");
    let state = AppState::new(store, test_auth())
        .with_users(test_users())
        .with_legacy_agent_token_enabled(allow_legacy_agent_token);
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
            agent_version: "0.2.0".to_owned(),
            labels: BTreeMap::new(),
            hardware: NodeHardware::default(),
        },
        platform: PlatformCapabilities {
            os: OsFamily::Linux,
            arch: "x86_64".to_owned(),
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
            name: "hermes-node-inst".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: InstanceState::Running,
            status_text: Some("Up 5m".to_owned()),
            health: HealthStatus::Healthy,
            ports: Vec::new(),
            url: None,
            version: None,
            image_digest: None,
            image_created_at: None,
            profile: None,
            desktop_status: None,
        }],
        metrics: None,
    }
}

fn signed_post_request(
    uri: &str,
    auth_node_id: Uuid,
    secret: &str,
    timestamp: i64,
    nonce: &str,
    body: Vec<u8>,
) -> Request<Body> {
    let ts_str = timestamp.to_string();
    let sig = sign_agent_request(secret, "POST", uri, &ts_str, nonce, &body);
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(AGENT_HEADER_NODE, auth_node_id.to_string())
        .header(AGENT_HEADER_TIMESTAMP, ts_str)
        .header(AGENT_HEADER_NONCE, nonce)
        .header(AGENT_HEADER_SIGNATURE, sig)
        .body(Body::from(body))
        .expect("build signed agent request")
}

async fn provision_node_credential(
    app: &axum::Router,
    node_id: Uuid,
) -> NodeCredentialIssuedResponse {
    let owner_basic = basic_header("owner-admin", "owner-password-123");
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/nodes/{node_id}/credentials"))
                .header(header::AUTHORIZATION, owner_basic)
                .body(Body::empty())
                .expect("build create cred req"),
        )
        .await
        .expect("create cred");
    assert_eq!(resp.status(), StatusCode::CREATED);
    serde_json::from_slice(&body_bytes(resp).await).expect("parse issued credential")
}

#[tokio::test]
async fn credential_create_returns_once_list_hides_secrets_and_owner_rbac_enforced() {
    let (_dir, state, app) = test_app(true).await;
    let node_id = Uuid::new_v4();
    let owner_basic = basic_header("owner-admin", "owner-password-123");

    // Non-owner roles (operator, support, viewer) are rejected with 403 on all credential endpoints.
    for (user, pass) in [
        ("op-user", "op-password-123"),
        ("support-user", "support-password-123"),
        ("viewer-user", "viewer-password-123"),
    ] {
        let auth = basic_header(user, pass);
        for (method, path) in [
            ("GET", format!("/api/v1/nodes/{node_id}/credentials")),
            ("POST", format!("/api/v1/nodes/{node_id}/credentials")),
            (
                "POST",
                format!("/api/v1/nodes/{node_id}/credentials/rotate"),
            ),
            ("DELETE", format!("/api/v1/nodes/{node_id}/credentials")),
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(&path)
                        .header(header::AUTHORIZATION, &auth)
                        .body(Body::empty())
                        .expect("build non-owner req"),
                )
                .await
                .expect("call non-owner req");
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "user={user} {method} {path} must be 403"
            );
        }
    }

    // Owner creates per-node credential -> 201 with plaintext token returned once.
    let issued = provision_node_credential(&app, node_id).await;
    assert_eq!(issued.credential.node_id, node_id);
    assert_eq!(issued.credential.status, NodeCredentialStatus::Active);
    assert!(issued.credential.rotated_at.is_none());
    assert!(issued.credential.last_used_at.is_none());
    assert!(issued.token.starts_with("bpa_"));
    assert!(issued.token.len() >= 47);

    // SQLite stores ONLY the SHA-256 hash, never plaintext token.
    let stored = state
        .store
        .list_active_node_credentials(node_id)
        .await
        .expect("query stored credentials");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].id, issued.credential.id);
    assert_eq!(
        stored[0].secret_hash,
        derive_agent_secret_hash(&issued.token)
    );
    assert_ne!(stored[0].secret_hash, issued.token);

    // Second POST while an active credential exists fails with 409 Conflict.
    let dup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/nodes/{node_id}/credentials"))
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build dup cred req"),
        )
        .await
        .expect("dup cred req");
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);
    let dup_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(dup_resp).await).expect("parse dup err");
    assert_eq!(dup_err.error.code, "credential_already_exists");

    // GET /api/v1/nodes/{id}/credentials hides both plaintext token and secret_hash.
    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/credentials"))
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build list cred req"),
        )
        .await
        .expect("list creds");
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_raw = body_bytes(list_resp).await;
    let list_text = String::from_utf8(list_raw.clone()).expect("utf8 list");
    assert!(
        !list_text.contains(&issued.token),
        "list response must never expose plaintext token"
    );
    assert!(
        !list_text.contains(&stored[0].secret_hash),
        "list response must never expose secret_hash"
    );
    let listed: NodeCredentialsListResponse =
        serde_json::from_slice(&list_raw).expect("parse list response");
    assert_eq!(listed.node_id, node_id);
    assert_eq!(listed.credentials.len(), 1);
    assert_eq!(listed.credentials[0].id, issued.credential.id);
    assert_eq!(listed.credentials[0].status, NodeCredentialStatus::Active);

    // Audit log recorded agent.credential.create without leaking secret material.
    let audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?action=agent.credential.create&limit=20")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build audit req"),
        )
        .await
        .expect("get audit");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit_raw = body_bytes(audit_resp).await;
    let audit_text = String::from_utf8(audit_raw.clone()).expect("utf8 audit");
    assert!(!audit_text.contains(&issued.token));
    assert!(!audit_text.contains(&stored[0].secret_hash));
    let audit: AuditLogResponse = serde_json::from_slice(&audit_raw).expect("parse audit");
    assert!(
        audit
            .events
            .iter()
            .any(|e| e.action == "agent.credential.create" && e.outcome == AuditOutcome::Success)
    );
}

#[tokio::test]
async fn per_node_hmac_valid_invalid_expired_replayed_rotated_and_revoked() {
    let (_dir, _state, app) = test_app(true).await;
    let node_id = Uuid::new_v4();
    let owner_basic = basic_header("owner-admin", "owner-password-123");
    let issued = provision_node_credential(&app, node_id).await;

    let hb = sample_heartbeat(node_id, "node-hmac-1");
    let hb_body = serde_json::to_vec(&hb).expect("encode hb");
    let now_ts = Utc::now().timestamp();

    // 1. Valid per-node HMAC heartbeat -> 202 Accepted and updates last_used_at.
    let ok_resp = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            &issued.token,
            now_ts,
            "nonce-valid-1",
            hb_body.clone(),
        ))
        .await
        .expect("valid signed hb");
    assert_eq!(ok_resp.status(), StatusCode::ACCEPTED);
    let ack: HeartbeatAck = serde_json::from_slice(&body_bytes(ok_resp).await).expect("parse ack");
    assert!(ack.ok);

    let list_after_use = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/nodes/{node_id}/credentials"))
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build list"),
        )
        .await
        .expect("list creds");
    let listed: NodeCredentialsListResponse =
        serde_json::from_slice(&body_bytes(list_after_use).await).expect("parse list");
    assert!(
        listed.credentials[0].last_used_at.is_some(),
        "last_used_at must be updated on successful per-node auth"
    );

    // 2. Replayed nonce -> 409 Conflict (nonce_replayed).
    let replay_resp = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            &issued.token,
            now_ts,
            "nonce-valid-1",
            hb_body.clone(),
        ))
        .await
        .expect("replayed hb");
    assert_eq!(replay_resp.status(), StatusCode::CONFLICT);
    let replay_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(replay_resp).await).expect("parse replay err");
    assert_eq!(replay_err.error.code, "nonce_replayed");

    // 3. Invalid signature (wrong secret) -> 401 Unauthorized (invalid_signature).
    let bad_sig_resp = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            "bpa_wrong_secret_value",
            now_ts,
            "nonce-bad-sig-1",
            hb_body.clone(),
        ))
        .await
        .expect("bad sig hb");
    assert_eq!(bad_sig_resp.status(), StatusCode::UNAUTHORIZED);
    let bad_sig_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(bad_sig_resp).await).expect("parse bad sig err");
    assert_eq!(bad_sig_err.error.code, "invalid_signature");

    // 4. Tampered body after signing -> 401 Unauthorized (invalid_signature).
    let ts_str = now_ts.to_string();
    let sig_for_original = sign_agent_request(
        &issued.token,
        "POST",
        "/api/v1/agents/heartbeat",
        &ts_str,
        "nonce-tampered-1",
        &hb_body,
    );
    let mut tampered_hb = hb.clone();
    tampered_hb.node.name = "tampered-name".to_owned();
    let tampered_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(AGENT_HEADER_NODE, node_id.to_string())
                .header(AGENT_HEADER_TIMESTAMP, &ts_str)
                .header(AGENT_HEADER_NONCE, "nonce-tampered-1")
                .header(AGENT_HEADER_SIGNATURE, sig_for_original)
                .body(Body::from(
                    serde_json::to_vec(&tampered_hb).expect("encode tampered"),
                ))
                .expect("build tampered"),
        )
        .await
        .expect("tampered hb");
    assert_eq!(tampered_resp.status(), StatusCode::UNAUTHORIZED);

    // 5. Partial X-Backplane-* headers must NOT silently fall back to legacy Bearer.
    let partial_hdr_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer legacy-agent-token-xyz")
                .header(AGENT_HEADER_NODE, node_id.to_string())
                .body(Body::from(hb_body.clone()))
                .expect("build partial header req"),
        )
        .await
        .expect("partial header req");
    assert_eq!(partial_hdr_resp.status(), StatusCode::UNAUTHORIZED);

    // 6. Expired timestamps (past >60s and future >60s) -> 401 Unauthorized (timestamp_expired).
    for stale_ts in [now_ts - 65, now_ts + 65] {
        let exp_resp = app
            .clone()
            .oneshot(signed_post_request(
                "/api/v1/agents/heartbeat",
                node_id,
                &issued.token,
                stale_ts,
                &format!("nonce-exp-{stale_ts}"),
                hb_body.clone(),
            ))
            .await
            .expect("expired hb");
        assert_eq!(exp_resp.status(), StatusCode::UNAUTHORIZED);
        let exp_err: ApiErrorBody =
            serde_json::from_slice(&body_bytes(exp_resp).await).expect("parse exp err");
        assert_eq!(exp_err.error.code, "timestamp_expired");
    }

    // 7. Rotate credential: old token immediately rejected, new token accepted, rotated_at populated.
    let rotate_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/nodes/{node_id}/credentials/rotate"))
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build rotate req"),
        )
        .await
        .expect("rotate cred");
    assert_eq!(rotate_resp.status(), StatusCode::OK);
    let rotated: NodeCredentialIssuedResponse =
        serde_json::from_slice(&body_bytes(rotate_resp).await).expect("parse rotated");
    assert_ne!(rotated.token, issued.token);
    assert_ne!(rotated.credential.id, issued.credential.id);
    assert!(rotated.credential.rotated_at.is_some());

    let old_after_rotate = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            &issued.token,
            now_ts,
            "nonce-old-after-rotate",
            hb_body.clone(),
        ))
        .await
        .expect("old after rotate");
    assert_eq!(old_after_rotate.status(), StatusCode::UNAUTHORIZED);

    let new_after_rotate = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            &rotated.token,
            now_ts,
            "nonce-new-after-rotate",
            hb_body.clone(),
        ))
        .await
        .expect("new after rotate");
    assert_eq!(new_after_rotate.status(), StatusCode::ACCEPTED);

    // 8. DELETE revokes active credential; subsequent signed request rejected with 401 credential_revoked.
    let revoke_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/nodes/{node_id}/credentials"))
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build revoke req"),
        )
        .await
        .expect("revoke cred");
    assert_eq!(revoke_resp.status(), StatusCode::OK);
    let revoke_body: RevokeNodeCredentialsResponse =
        serde_json::from_slice(&body_bytes(revoke_resp).await).expect("parse revoke");
    assert!(revoke_body.ok);
    assert_eq!(revoke_body.revoked_count, 1);

    let after_revoke = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            &rotated.token,
            now_ts,
            "nonce-after-revoke",
            hb_body,
        ))
        .await
        .expect("after revoke");
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);
    let revoke_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(after_revoke).await).expect("parse revoke err");
    assert_eq!(revoke_err.error.code, "credential_revoked");

    // 9. Verify audit trail contains rotate, revoke, and auth failures without leaking secrets.
    let audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?limit=100")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build audit query"),
        )
        .await
        .expect("audit query");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit_raw = body_bytes(audit_resp).await;
    let audit_text = String::from_utf8(audit_raw.clone()).expect("utf8 audit");
    assert!(!audit_text.contains(&issued.token));
    assert!(!audit_text.contains(&rotated.token));
    let audit: AuditLogResponse = serde_json::from_slice(&audit_raw).expect("parse audit");
    let actions: Vec<&str> = audit.events.iter().map(|e| e.action.as_str()).collect();
    assert!(actions.contains(&"agent.credential.create"));
    assert!(actions.contains(&"agent.credential.rotate"));
    assert!(actions.contains(&"agent.credential.revoke"));
    assert!(actions.contains(&"agent.auth.failure"));
}

#[tokio::test]
async fn cross_node_heartbeat_and_job_result_spoofing_are_rejected_and_audited() {
    let (_dir, _state, app) = test_app(false).await;
    let owner_basic = basic_header("owner-admin", "owner-password-123");

    let node_a = Uuid::new_v4();
    let node_b = Uuid::new_v4();
    let cred_a = provision_node_credential(&app, node_a).await;
    let cred_b = provision_node_credential(&app, node_b).await;

    let now_ts = Utc::now().timestamp();
    let hb_a = sample_heartbeat(node_a, "node-alpha");
    let hb_b = sample_heartbeat(node_b, "node-beta");

    // Register both nodes with their own valid per-node credentials.
    let resp_a = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_a,
            &cred_a.token,
            now_ts,
            "nonce-reg-a",
            serde_json::to_vec(&hb_a).expect("encode hb_a"),
        ))
        .await
        .expect("reg a");
    assert_eq!(resp_a.status(), StatusCode::ACCEPTED);

    let resp_b = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_b,
            &cred_b.token,
            now_ts,
            "nonce-reg-b",
            serde_json::to_vec(&hb_b).expect("encode hb_b"),
        ))
        .await
        .expect("reg b");
    assert_eq!(resp_b.status(), StatusCode::ACCEPTED);

    // Cross-node heartbeat spoofing: Node B authenticates as Node B but sends body.node_id = Node A -> 409.
    let spoof_hb = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_b,
            &cred_b.token,
            now_ts,
            "nonce-spoof-hb",
            serde_json::to_vec(&hb_a).expect("encode spoof hb_a"),
        ))
        .await
        .expect("spoof hb");
    assert_eq!(spoof_hb.status(), StatusCode::CONFLICT);
    let spoof_hb_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(spoof_hb).await).expect("parse spoof hb err");
    assert_eq!(spoof_hb_err.error.code, "node_id_mismatch");

    // Create a managed instance job assigned to Node A and claim it via Node A's signed heartbeat.
    let create_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/instances")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::from(
                    serde_json::to_vec(&CreateInstanceRequest {
                        name: "hermes-alpha-1".to_owned(),
                        node_id: node_a,
                        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
                        host_port: 19510,
                        profile: InstanceProfile::Desktop,
                        public_url: None,
                        webapp_username: None,
                        provision_webapp: false,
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
                .expect("build create"),
        )
        .await
        .expect("create instance");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(create_resp).await).expect("parse create");

    let claim_resp = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_a,
            &cred_a.token,
            now_ts,
            "nonce-claim-a",
            serde_json::to_vec(&hb_a).expect("encode claim hb_a"),
        ))
        .await
        .expect("claim a");
    assert_eq!(claim_resp.status(), StatusCode::ACCEPTED);
    let claim_ack: HeartbeatAck =
        serde_json::from_slice(&body_bytes(claim_resp).await).expect("parse claim ack");
    assert_eq!(claim_ack.jobs.len(), 1);
    let job_id = claim_ack.jobs[0].id.clone();
    let result_uri = format!("/api/v1/agents/jobs/{job_id}/result");

    // Cross-node job result attack 1: Node B signs with Node B creds but sets payload.node_id = Node A -> 409.
    let spoof_res_1 = app
        .clone()
        .oneshot(signed_post_request(
            &result_uri,
            node_b,
            &cred_b.token,
            now_ts,
            "nonce-spoof-res-1",
            serde_json::to_vec(&JobResultRequest {
                node_id: node_a,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            })
            .expect("encode spoof res 1"),
        ))
        .await
        .expect("spoof res 1");
    assert_eq!(spoof_res_1.status(), StatusCode::CONFLICT);
    let err1: ApiErrorBody =
        serde_json::from_slice(&body_bytes(spoof_res_1).await).expect("parse err1");
    assert_eq!(err1.error.code, "node_id_mismatch");

    // Cross-node job result attack 2: Node B signs with Node B creds and payload.node_id = Node B
    // for Node A's job -> 409 job_node_mismatch.
    let spoof_res_2 = app
        .clone()
        .oneshot(signed_post_request(
            &result_uri,
            node_b,
            &cred_b.token,
            now_ts,
            "nonce-spoof-res-2",
            serde_json::to_vec(&JobResultRequest {
                node_id: node_b,
                status: JobResultStatus::Succeeded,
                result: None,
                error: None,
            })
            .expect("encode spoof res 2"),
        ))
        .await
        .expect("spoof res 2");
    assert_eq!(spoof_res_2.status(), StatusCode::CONFLICT);
    let err2: ApiErrorBody =
        serde_json::from_slice(&body_bytes(spoof_res_2).await).expect("parse err2");
    assert_eq!(err2.error.code, "job_node_mismatch");

    // Legitimate Node A completes its own job -> 200 OK.
    let ok_res = app
        .clone()
        .oneshot(signed_post_request(
            &result_uri,
            node_a,
            &cred_a.token,
            now_ts,
            "nonce-ok-res-a",
            serde_json::to_vec(&JobResultRequest {
                node_id: node_a,
                status: JobResultStatus::Succeeded,
                result: Some(serde_json::json!({"container_id": "cid-alpha"})),
                error: None,
            })
            .expect("encode ok res"),
        ))
        .await
        .expect("ok res");
    assert_eq!(ok_res.status(), StatusCode::OK);
    let done: JobSummary = serde_json::from_slice(&body_bytes(ok_res).await).expect("parse done");
    assert_eq!(done.id, created.job.id);

    // Confirm all 3 cross-node spoofing attempts were audited as Denied.
    let audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?action=agent.auth.failure&outcome=denied&limit=20")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build audit req"),
        )
        .await
        .expect("audit req");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit: AuditLogResponse =
        serde_json::from_slice(&body_bytes(audit_resp).await).expect("parse audit");
    assert!(
        audit.total >= 3,
        "expected >= 3 denied cross-node agent.auth.failure events, got {}",
        audit.total
    );
}

#[tokio::test]
async fn legacy_agent_bearer_can_be_disabled_while_per_node_and_healthz_continue_working() {
    let (_dir, _state, app) = test_app(false).await;
    let owner_basic = basic_header("owner-admin", "owner-password-123");
    let node_id = Uuid::new_v4();
    let hb = sample_heartbeat(node_id, "node-strict-1");
    let hb_body = serde_json::to_vec(&hb).expect("encode hb");

    // /healthz remains untouched and public.
    let health = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .expect("build healthz"),
        )
        .await
        .expect("healthz");
    assert_eq!(health.status(), StatusCode::OK);
    let ok: OkResponse = serde_json::from_slice(&body_bytes(health).await).expect("parse ok");
    assert!(ok.ok);

    // Legacy global Bearer token is rejected when allow_legacy_agent_token = false.
    let legacy_rejected = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer legacy-agent-token-xyz")
                .body(Body::from(hb_body.clone()))
                .expect("build legacy hb"),
        )
        .await
        .expect("legacy hb");
    assert_eq!(legacy_rejected.status(), StatusCode::UNAUTHORIZED);
    assert!(
        !legacy_rejected
            .headers()
            .contains_key(header::WWW_AUTHENTICATE)
    );
    let legacy_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(legacy_rejected).await).expect("parse legacy err");
    assert_eq!(legacy_err.error.code, "legacy_agent_auth_disabled");

    // Provision per-node credential for the new node and authenticate cleanly with HMAC headers.
    let issued = provision_node_credential(&app, node_id).await;
    let signed_ok = app
        .clone()
        .oneshot(signed_post_request(
            "/api/v1/agents/heartbeat",
            node_id,
            &issued.token,
            Utc::now().timestamp(),
            "nonce-strict-1",
            hb_body,
        ))
        .await
        .expect("signed hb");
    assert_eq!(signed_ok.status(), StatusCode::ACCEPTED);

    // Node is now visible online in fleet.
    let fleet_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build fleet"),
        )
        .await
        .expect("get fleet");
    assert_eq!(fleet_resp.status(), StatusCode::OK);
    let fleet: FleetSnapshot =
        serde_json::from_slice(&body_bytes(fleet_resp).await).expect("parse fleet");
    assert_eq!(fleet.nodes.len(), 1);
    assert_eq!(fleet.nodes[0].id, node_id);
}
