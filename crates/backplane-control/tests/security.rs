//! Integration tests for Phase 1a security hardening: admin session lifecycle, CSRF/Origin
//! checks, RBAC enforcement, login rate limiting, security headers, DB users, and audit logging.

use std::collections::BTreeMap;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use backplane_control::auth::{CSRF_HEADER_NAME, SESSION_COOKIE_NAME};
use backplane_control::config::{AuthConfig, ConfiguredUser};
use backplane_control::crypto::{hash_password_with_iterations, sha256_hex};
use backplane_control::db::Store;
use backplane_control::{AppState, build_router};
use backplane_domain::{
    AgentHeartbeat, ApiErrorBody, AuditLogResponse, AuditOutcome, AuthMethod,
    CreateInstanceRequest, CreateInstanceResponse, HealthStatus, InstanceAction,
    InstanceActionRequest, InstanceProfile, InstanceState, JobResultRequest, JobResultStatus,
    LoginRequest, NodeFacts, NodeHardware, OsFamily, PlatformCapabilities, RemoveInstanceRequest,
    RemoveMode, ReportedInstance, Role, RuntimeKind, SessionInfo, SupportTier,
    UpdateInstanceRequest, UpdateInstanceResourcesRequest,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{Duration, SecondsFormat, Utc};
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;
use uuid::Uuid;

fn test_auth() -> AuthConfig {
    AuthConfig {
        admin_user: "owner-admin".to_owned(),
        admin_password: "owner-password-123".to_owned(),
        agent_token: "agent-token-sec".to_owned(),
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

async fn security_test_app() -> (TempDir, AppState, axum::Router) {
    let dir = tempfile::tempdir().expect("create temp dir");
    let db_path = dir.path().join("security-test.db");
    let archive_root = dir.path().join("archives");
    let url = format!("sqlite://{}", db_path.display());
    let store = Store::connect(&url).await.expect("connect sqlite");
    let state = AppState::new(store, test_auth())
        .with_users(test_users())
        .with_archive_root(archive_root);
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

fn extract_session_cookie_token(response: &axum::response::Response) -> (String, String) {
    let set_cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("response must include Set-Cookie header")
        .to_owned();
    let prefix = format!("{SESSION_COOKIE_NAME}=");
    let token = set_cookie
        .split(';')
        .next()
        .and_then(|pair| pair.strip_prefix(&prefix))
        .expect("Set-Cookie must start with backplane_session=")
        .to_owned();
    (token, set_cookie)
}

async fn login_session(
    app: &axum::Router,
    username: &str,
    password: &str,
    ip: &str,
    https: bool,
) -> (String, String, SessionInfo) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", ip);
    if https {
        builder = builder.header("x-forwarded-proto", "https");
    }
    let resp = app
        .clone()
        .oneshot(
            builder
                .body(Body::from(
                    serde_json::to_vec(&LoginRequest {
                        username: username.to_owned(),
                        password: password.to_owned(),
                    })
                    .expect("encode login"),
                ))
                .expect("build login request"),
        )
        .await
        .expect("call login");
    assert_eq!(resp.status(), StatusCode::OK, "login for {username} failed");
    let (token, set_cookie) = extract_session_cookie_token(&resp);
    let session: SessionInfo =
        serde_json::from_slice(&body_bytes(resp).await).expect("parse SessionInfo");
    (token, set_cookie, session)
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
            name: "hermes-unmanaged".to_owned(),
            image: "ghcr.io/hermes/hermes-desktop:latest".to_owned(),
            state: InstanceState::Running,
            status_text: Some("Up 10m".to_owned()),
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

async fn seed_node_and_managed_instance(app: &axum::Router) -> (Uuid, CreateInstanceResponse) {
    let node_id = Uuid::new_v4();
    let hb = sample_heartbeat(node_id, "node-sec-1");
    let owner_basic = basic_header("owner-admin", "owner-password-123");

    let hb_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-sec")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build hb"),
        )
        .await
        .expect("send hb");
    assert_eq!(hb_resp.status(), StatusCode::ACCEPTED);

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
                        name: "hermes-sec".to_owned(),
                        node_id,
                        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
                        host_port: 19410,
                        profile: InstanceProfile::Desktop,
                        public_url: Some("https://sec.example.com".to_owned()),
                        webapp_username: Some("ops".to_owned()),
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
                .expect("build create"),
        )
        .await
        .expect("create instance");
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let created: CreateInstanceResponse =
        serde_json::from_slice(&body_bytes(create_resp).await).expect("parse create");

    // Claim and succeed create job so subsequent mutations do not hit job_in_progress.
    let _ = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/agents/heartbeat")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-sec")
                .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                .expect("build claim hb"),
        )
        .await
        .expect("claim hb");
    let done = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/agents/jobs/{}/result", created.job.id))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer agent-token-sec")
                .body(Body::from(
                    serde_json::to_vec(&JobResultRequest {
                        node_id,
                        status: JobResultStatus::Succeeded,
                        result: Some(serde_json::json!({"container_id": "cid-sec"})),
                        error: None,
                    })
                    .expect("encode job result"),
                ))
                .expect("build job result"),
        )
        .await
        .expect("complete job");
    assert_eq!(done.status(), StatusCode::OK);

    (node_id, created)
}

#[tokio::test]
async fn session_login_cookie_flags_hash_storage_rotation_expiry_logout_and_revoke() {
    let (_dir, state, app) = security_test_app().await;

    // 1. Login over HTTP: HttpOnly, SameSite=Strict, Path=/, Max-Age=43200, NO Secure flag.
    let (tok1, set_cookie_http, sess1) =
        login_session(&app, "owner-admin", "owner-password-123", "10.1.1.1", false).await;
    assert_eq!(sess1.user, "owner-admin");
    assert_eq!(sess1.role, Role::Owner);
    assert_eq!(sess1.auth_method, AuthMethod::Session);
    let sid1 = sess1.session_id.clone().expect("session id present");
    let csrf1 = sess1.csrf_token.clone().expect("csrf token present");
    assert!(set_cookie_http.contains("HttpOnly"));
    assert!(set_cookie_http.contains("SameSite=Strict"));
    assert!(set_cookie_http.contains("Path=/"));
    assert!(set_cookie_http.contains("Max-Age=43200"));
    assert!(!set_cookie_http.contains("Secure"));

    // Database stores ONLY SHA-256 hash, never the plaintext cookie token.
    let stored1 = state
        .store
        .get_session_by_id(&sid1)
        .await
        .expect("query session")
        .expect("session exists");
    assert_eq!(stored1.token_hash, sha256_hex(tok1.as_bytes()));
    assert_ne!(stored1.token_hash, tok1);
    assert!(stored1.revoked_at.is_none());

    // 2. GET /auth/session works with cookie and returns the exact same session-bound CSRF token.
    let sess_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/auth/session")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                .body(Body::empty())
                .expect("build session req"),
        )
        .await
        .expect("get session");
    assert_eq!(sess_resp.status(), StatusCode::OK);
    let fetched: SessionInfo =
        serde_json::from_slice(&body_bytes(sess_resp).await).expect("parse session");
    assert_eq!(fetched.session_id.as_deref(), Some(sid1.as_str()));
    assert_eq!(fetched.csrf_token.as_deref(), Some(csrf1.as_str()));

    // 3. Re-login presenting old cookie rotates token over HTTPS (Secure flag set) and revokes old session.
    let relogin_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                .header("x-forwarded-proto", "https")
                .header("x-forwarded-for", "10.1.1.1")
                .body(Body::from(
                    serde_json::to_vec(&LoginRequest {
                        username: "owner-admin".to_owned(),
                        password: "owner-password-123".to_owned(),
                    })
                    .expect("encode relogin"),
                ))
                .expect("build relogin"),
        )
        .await
        .expect("relogin");
    assert_eq!(relogin_resp.status(), StatusCode::OK);
    let (tok2, set_cookie_https) = extract_session_cookie_token(&relogin_resp);
    let sess2: SessionInfo =
        serde_json::from_slice(&body_bytes(relogin_resp).await).expect("parse sess2");
    assert!(set_cookie_https.contains("Secure"));
    assert_ne!(tok1, tok2);
    assert_ne!(sess1.session_id, sess2.session_id);
    assert_ne!(sess1.csrf_token, sess2.csrf_token);

    // Old token is now revoked and rejected with 401.
    let old_rejected = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/auth/session")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                .body(Body::empty())
                .expect("build old session check"),
        )
        .await
        .expect("old session check");
    assert_eq!(old_rejected.status(), StatusCode::UNAUTHORIZED);

    // 4. Idle timeout (30m): backdate last_seen_at by 31m -> session rejected with 401.
    let sid2 = sess2.session_id.clone().expect("sid2");
    state
        .store
        .set_session_last_seen(&sid2, Utc::now() - Duration::minutes(31))
        .await
        .expect("backdate last_seen");
    let idle_expired = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok2}"))
                .body(Body::empty())
                .expect("build idle expired req"),
        )
        .await
        .expect("idle expired req");
    assert_eq!(idle_expired.status(), StatusCode::UNAUTHORIZED);

    // 5. Absolute expiry (12h): login fresh session, backdate expires_at into past -> 401.
    let (tok3, _, sess3) =
        login_session(&app, "owner-admin", "owner-password-123", "10.1.1.2", false).await;
    let sid3 = sess3.session_id.clone().expect("sid3");
    state
        .store
        .set_session_expires_at(&sid3, Utc::now() - Duration::seconds(5))
        .await
        .expect("backdate expires_at");
    let abs_expired = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok3}"))
                .body(Body::empty())
                .expect("build abs expired req"),
        )
        .await
        .expect("abs expired req");
    assert_eq!(abs_expired.status(), StatusCode::UNAUTHORIZED);

    // 6. Logout requires CSRF for cookie auth, revokes session, clears cookie, and blocks reuse.
    let (tok4, _, sess4) =
        login_session(&app, "owner-admin", "owner-password-123", "10.1.1.3", true).await;
    let csrf4 = sess4.csrf_token.expect("csrf4");
    let logout_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/logout")
                .header("x-forwarded-proto", "https")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok4}"))
                .header(CSRF_HEADER_NAME, &csrf4)
                .body(Body::empty())
                .expect("build logout"),
        )
        .await
        .expect("logout");
    assert_eq!(logout_resp.status(), StatusCode::OK);
    let clear_hdr = logout_resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("clear cookie header");
    assert!(clear_hdr.contains("Max-Age=0"));
    assert!(clear_hdr.contains("Secure"));

    let after_logout = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok4}"))
                .body(Body::empty())
                .expect("build post-logout req"),
        )
        .await
        .expect("post-logout req");
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

    // 7. Owner revokes another user's session via POST /auth/sessions/{id}/revoke.
    let (op_tok, _, op_sess) =
        login_session(&app, "op-user", "op-password-123", "10.1.1.4", false).await;
    let op_sid = op_sess.session_id.expect("op_sid");
    let (owner_tok, _, owner_sess) =
        login_session(&app, "owner-admin", "owner-password-123", "10.1.1.5", false).await;
    let owner_csrf = owner_sess.csrf_token.expect("owner_csrf");

    let revoke_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/auth/sessions/{op_sid}/revoke"))
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={owner_tok}"))
                .header(CSRF_HEADER_NAME, &owner_csrf)
                .body(Body::empty())
                .expect("build revoke req"),
        )
        .await
        .expect("revoke session");
    assert_eq!(revoke_resp.status(), StatusCode::OK);

    let op_after_revoke = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={op_tok}"))
                .body(Body::empty())
                .expect("build op check"),
        )
        .await
        .expect("op check");
    assert_eq!(op_after_revoke.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn csrf_and_origin_protection_enforced_for_cookie_writes_but_basic_is_exempt() {
    let (_dir, _state, app) = security_test_app().await;
    let (_node_id, created) = seed_node_and_managed_instance(&app).await;

    let (tok1, _, sess1) =
        login_session(&app, "owner-admin", "owner-password-123", "10.2.0.1", false).await;
    let csrf1 = sess1.csrf_token.expect("csrf1");
    let (_tok2, _, sess2) =
        login_session(&app, "op-user", "op-password-123", "10.2.0.2", false).await;
    let other_csrf = sess2.csrf_token.expect("other_csrf");

    let action_uri = format!("/api/v1/instances/{}/actions", created.instance.id);
    let stop_body = serde_json::to_vec(&InstanceActionRequest {
        action: InstanceAction::Stop,
    })
    .expect("encode stop");

    // 1. Missing X-CSRF-Token on cookie write -> 403 csrf_invalid.
    let no_csrf = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&action_uri)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                .body(Body::from(stop_body.clone()))
                .expect("build req"),
        )
        .await
        .expect("no csrf");
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    let no_csrf_err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(no_csrf).await).expect("parse err");
    assert_eq!(no_csrf_err.error.code, "csrf_invalid");

    // 2. Wrong or another session's X-CSRF-Token -> 403 csrf_invalid.
    for bad_csrf in ["not-valid-csrf", other_csrf.as_str()] {
        let wrong_csrf = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(&action_uri)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                    .header(CSRF_HEADER_NAME, bad_csrf)
                    .body(Body::from(stop_body.clone()))
                    .expect("build req"),
            )
            .await
            .expect("wrong csrf");
        assert_eq!(wrong_csrf.status(), StatusCode::FORBIDDEN);
        let err: ApiErrorBody =
            serde_json::from_slice(&body_bytes(wrong_csrf).await).expect("parse err");
        assert_eq!(err.error.code, "csrf_invalid");
    }

    // 3. Mismatched Origin header on cookie write (even with valid CSRF!) -> 403 origin_mismatch.
    for bad_origin in [
        "https://evil.example.com",
        "http://evil.example.com",
        "null",
    ] {
        let bad_origin_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(&action_uri)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::HOST, "backplane.internal:8787")
                    .header(header::ORIGIN, bad_origin)
                    .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                    .header(CSRF_HEADER_NAME, &csrf1)
                    .body(Body::from(stop_body.clone()))
                    .expect("build req"),
            )
            .await
            .expect("bad origin");
        assert_eq!(
            bad_origin_resp.status(),
            StatusCode::FORBIDDEN,
            "origin={bad_origin}"
        );
        let err: ApiErrorBody =
            serde_json::from_slice(&body_bytes(bad_origin_resp).await).expect("parse err");
        assert_eq!(err.error.code, "origin_mismatch");
    }

    // 4. Matching Origin + valid X-CSRF-Token succeeds!
    let ok_cookie_write = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&action_uri)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::HOST, "backplane.internal:8787")
                .header(header::ORIGIN, "http://backplane.internal:8787")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok1}"))
                .header(CSRF_HEADER_NAME, &csrf1)
                .body(Body::from(stop_body.clone()))
                .expect("build req"),
        )
        .await
        .expect("ok cookie write");
    assert_eq!(ok_cookie_write.status(), StatusCode::ACCEPTED);

    // 5. Legacy Basic auth write is CSRF-exempt and Origin-exempt (for automation).
    let basic_write = app
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!(
                    "/api/v1/instances/{}/resources",
                    created.instance.id
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::AUTHORIZATION,
                    basic_header("owner-admin", "owner-password-123"),
                )
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceResourcesRequest {
                        pids_limit: Some(768),
                        ..Default::default()
                    })
                    .expect("encode patch"),
                ))
                .expect("build basic write"),
        )
        .await
        .expect("basic write");
    // Job is in progress from step 4 -> 409 conflict proves auth/CSRF/RBAC passed!
    assert_eq!(basic_write.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn rbac_enforces_owner_operator_support_viewer_boundaries() {
    let (_dir, state, app) = security_test_app().await;
    let (node_id, created) = seed_node_and_managed_instance(&app).await;
    let inst_id = created.instance.id.0.clone();

    let (viewer_tok, _, viewer_sess) = login_session(
        &app,
        "viewer-user",
        "viewer-password-123",
        "10.3.0.1",
        false,
    )
    .await;
    let viewer_csrf = viewer_sess.csrf_token.expect("viewer csrf");
    assert_eq!(viewer_sess.role, Role::Viewer);

    let (support_tok, _, support_sess) = login_session(
        &app,
        "support-user",
        "support-password-123",
        "10.3.0.2",
        false,
    )
    .await;
    let support_csrf = support_sess.csrf_token.expect("support csrf");
    assert_eq!(support_sess.role, Role::Support);

    let (op_tok, _, op_sess) =
        login_session(&app, "op-user", "op-password-123", "10.3.0.3", false).await;
    let op_csrf = op_sess.csrf_token.expect("op csrf");
    assert_eq!(op_sess.role, Role::Operator);

    let (owner_tok, _, owner_sess) =
        login_session(&app, "owner-admin", "owner-password-123", "10.3.0.4", false).await;
    let owner_csrf = owner_sess.csrf_token.expect("owner csrf");
    assert_eq!(owner_sess.role, Role::Owner);

    // All 4 roles can read fleet, node metrics, job status, and OpenAPI.
    for (label, tok) in [
        ("viewer", &viewer_tok),
        ("support", &support_tok),
        ("operator", &op_tok),
        ("owner", &owner_tok),
    ] {
        for path in [
            "/api/v1/fleet".to_owned(),
            format!("/api/v1/nodes/{node_id}/metrics"),
            format!("/api/v1/jobs/{}", created.job.id),
            "/api/v1/openapi.json".to_owned(),
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(&path)
                        .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok}"))
                        .body(Body::empty())
                        .expect("build read req"),
                )
                .await
                .expect("read req");
            assert_eq!(resp.status(), StatusCode::OK, "role={label} path={path}");
        }
    }

    // Viewer and Support are denied (403) on ALL mutation routes, artifact download, audit, and revoke.
    let create_body = serde_json::to_vec(&CreateInstanceRequest {
        name: "hermes-denied".to_owned(),
        node_id,
        image: "ghcr.io/hermes/hermes-desktop:v1".to_owned(),
        host_port: 19450,
        profile: InstanceProfile::Desktop,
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
    .expect("encode create");
    let action_body = serde_json::to_vec(&InstanceActionRequest {
        action: InstanceAction::Restart,
    })
    .expect("encode action");
    let remove_body = serde_json::to_vec(&RemoveInstanceRequest {
        mode: RemoveMode::Export,
        delete_data: false,
    })
    .expect("encode remove");
    let update_body = serde_json::to_vec(&UpdateInstanceRequest {
        image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
    })
    .expect("encode update");
    let res_body = serde_json::to_vec(&UpdateInstanceResourcesRequest {
        pids_limit: Some(512),
        ..Default::default()
    })
    .expect("encode resources");

    let denied_for_viewer_and_support: Vec<(&str, String, Vec<u8>)> = vec![
        ("POST", "/api/v1/instances".to_owned(), create_body.clone()),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/actions"),
            action_body.clone(),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/remove"),
            remove_body.clone(),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/update"),
            update_body.clone(),
        ),
        (
            "PATCH",
            format!("/api/v1/instances/{inst_id}/resources"),
            res_body.clone(),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/resources/apply"),
            res_body.clone(),
        ),
        (
            "GET",
            format!("/api/v1/jobs/{}/artifact", created.job.id),
            Vec::new(),
        ),
        ("GET", "/api/v1/audit".to_owned(), Vec::new()),
        (
            "POST",
            format!(
                "/auth/sessions/{}/revoke",
                owner_sess.session_id.as_deref().unwrap_or("x")
            ),
            Vec::new(),
        ),
    ];

    for (role_label, tok, csrf) in [
        ("viewer", &viewer_tok, &viewer_csrf),
        ("support", &support_tok, &support_csrf),
    ] {
        for (method, path, body) in &denied_for_viewer_and_support {
            let mut builder = Request::builder()
                .method(*method)
                .uri(path)
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok}"));
            if *method != "GET" {
                builder = builder
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(CSRF_HEADER_NAME, csrf);
            }
            let resp = app
                .clone()
                .oneshot(builder.body(Body::from(body.clone())).expect("build req"))
                .await
                .expect("call req");
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "role={role_label} {method} {path} must be 403"
            );
            let err: ApiErrorBody =
                serde_json::from_slice(&body_bytes(resp).await).expect("parse 403 err");
            assert_eq!(err.error.code, "forbidden");
        }
    }

    // Operator CAN execute lifecycle actions (start/stop/restart/remove/archive/export),
    // but is DENIED (403) on owner-only routes (create, update, resources, audit, revoke).
    let op_action = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/instances/{inst_id}/actions"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={op_tok}"))
                .header(CSRF_HEADER_NAME, &op_csrf)
                .body(Body::from(action_body))
                .expect("build op action"),
        )
        .await
        .expect("op action");
    assert_eq!(op_action.status(), StatusCode::ACCEPTED);

    // Operator can reach /artifact (returns 400 invalid_job_kind for create job rather than 403!).
    let op_artifact = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/jobs/{}/artifact", created.job.id))
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={op_tok}"))
                .body(Body::empty())
                .expect("build op artifact"),
        )
        .await
        .expect("op artifact");
    assert_eq!(op_artifact.status(), StatusCode::BAD_REQUEST);

    for (method, path, body) in [
        ("POST", "/api/v1/instances".to_owned(), create_body),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/update"),
            update_body,
        ),
        (
            "PATCH",
            format!("/api/v1/instances/{inst_id}/resources"),
            res_body.clone(),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/resources/apply"),
            res_body,
        ),
        ("GET", "/api/v1/audit".to_owned(), Vec::new()),
    ] {
        let mut builder = Request::builder()
            .method(method)
            .uri(&path)
            .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={op_tok}"));
        if method != "GET" {
            builder = builder
                .header(header::CONTENT_TYPE, "application/json")
                .header(CSRF_HEADER_NAME, &op_csrf);
        }
        let resp = app
            .clone()
            .oneshot(builder.body(Body::from(body)).expect("build op denied"))
            .await
            .expect("op denied");
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "operator {method} {path} must be 403"
        );
    }

    // DB-stored admin_users login with PBKDF2-HMAC-SHA256 works, and disabled DB users are rejected.
    let db_hash = hash_password_with_iterations("db-secret-pass", 2_000);
    state
        .store
        .upsert_user("db-operator", &db_hash, Role::Operator, false, Utc::now())
        .await
        .expect("insert db user");
    let (_, _, db_sess) =
        login_session(&app, "db-operator", "db-secret-pass", "10.3.0.9", false).await;
    assert_eq!(db_sess.user, "db-operator");
    assert_eq!(db_sess.role, Role::Operator);

    state
        .store
        .upsert_user("db-operator", &db_hash, Role::Operator, true, Utc::now())
        .await
        .expect("disable db user");
    let disabled_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-forwarded-for", "10.3.0.10")
                .body(Body::from(
                    serde_json::to_vec(&LoginRequest {
                        username: "db-operator".to_owned(),
                        password: "db-secret-pass".to_owned(),
                    })
                    .expect("encode login"),
                ))
                .expect("build disabled login"),
        )
        .await
        .expect("disabled login");
    assert_eq!(disabled_resp.status(), StatusCode::UNAUTHORIZED);

    // Owner can read GET /api/v1/audit and verify rbac.denied events were recorded.
    let audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?action=rbac.denied&limit=50")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={owner_tok}"))
                .body(Body::empty())
                .expect("build audit req"),
        )
        .await
        .expect("get audit");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit: AuditLogResponse =
        serde_json::from_slice(&body_bytes(audit_resp).await).expect("parse audit");
    assert!(
        audit.total >= 10,
        "expected >= 10 rbac.denied audit entries, got {}",
        audit.total
    );
    assert!(
        audit
            .events
            .iter()
            .all(|e| e.action == "rbac.denied" && e.outcome == AuditOutcome::Denied)
    );
    let _ = owner_csrf;
}

#[tokio::test]
async fn login_rate_limiting_locks_out_after_five_failures_and_success_clears() {
    let (_dir, _state, app) = security_test_app().await;

    // 4 bad attempts for ip A + owner-admin -> 401 each; then 1 valid attempt succeeds and clears counter.
    for _ in 0..4 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-for", "192.0.2.10")
                    .body(Body::from(
                        serde_json::to_vec(&LoginRequest {
                            username: "owner-admin".to_owned(),
                            password: "wrong".to_owned(),
                        })
                        .expect("encode bad login"),
                    ))
                    .expect("build bad login"),
            )
            .await
            .expect("bad login");
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let (_, _, ok_sess) = login_session(
        &app,
        "owner-admin",
        "owner-password-123",
        "192.0.2.10",
        false,
    )
    .await;
    assert_eq!(ok_sess.user, "owner-admin");

    // Now send 5 consecutive bad attempts for ip B + owner-admin -> 401 on 1..=5, then 429 with Retry-After on 6th even with valid password!
    for attempt in 1..=5 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-forwarded-for", "192.0.2.20")
                    .body(Body::from(
                        serde_json::to_vec(&LoginRequest {
                            username: "owner-admin".to_owned(),
                            password: format!("bad-{attempt}"),
                        })
                        .expect("encode bad login"),
                    ))
                    .expect("build bad login"),
            )
            .await
            .expect("bad login");
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "attempt {attempt}");
    }

    let locked_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-forwarded-for", "192.0.2.20")
                .body(Body::from(
                    serde_json::to_vec(&LoginRequest {
                        username: "owner-admin".to_owned(),
                        password: "owner-password-123".to_owned(),
                    })
                    .expect("encode locked login"),
                ))
                .expect("build locked login"),
        )
        .await
        .expect("locked login");
    assert_eq!(locked_resp.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after: i64 = locked_resp
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .expect("Retry-After header required")
        .parse()
        .expect("Retry-After must be integer seconds");
    assert!(
        retry_after > 0 && retry_after <= 900,
        "unexpected Retry-After={retry_after}"
    );
    let err: ApiErrorBody =
        serde_json::from_slice(&body_bytes(locked_resp).await).expect("parse 429 err");
    assert_eq!(err.error.code, "rate_limited");

    // Different IP is not locked out for the same username.
    let (_, _, other_ip_sess) = login_session(
        &app,
        "owner-admin",
        "owner-password-123",
        "192.0.2.21",
        false,
    )
    .await;
    assert_eq!(other_ip_sess.user, "owner-admin");

    // Audit log recorded login failures and locked_out event.
    let audit_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?outcome=locked_out")
                .header(
                    header::AUTHORIZATION,
                    basic_header("owner-admin", "owner-password-123"),
                )
                .body(Body::empty())
                .expect("build audit req"),
        )
        .await
        .expect("audit req");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit: AuditLogResponse =
        serde_json::from_slice(&body_bytes(audit_resp).await).expect("parse audit");
    assert_eq!(audit.total, 1);
    assert_eq!(audit.events[0].action, "auth.login");
    assert_eq!(audit.events[0].ip.as_deref(), Some("192.0.2.20"));
}

#[tokio::test]
async fn security_headers_applied_across_api_auth_and_https_requests() {
    let (_dir, _state, app) = security_test_app().await;
    let owner_basic = basic_header("owner-admin", "owner-password-123");

    // Plain HTTP API request: no HSTS, has no-store, nosniff, no-referrer, DENY, CSP frame-ancestors 'none', Permissions-Policy.
    let http_api = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build http api req"),
        )
        .await
        .expect("http api req");
    assert_eq!(http_api.status(), StatusCode::OK);
    assert_eq!(
        http_api
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        http_api
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        http_api
            .headers()
            .get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        http_api
            .headers()
            .get(header::X_FRAME_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    let csp = http_api
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .expect("CSP present");
    assert!(csp.contains("frame-ancestors 'none'"), "csp={csp}");
    assert!(
        http_api.headers().contains_key("permissions-policy"),
        "Permissions-Policy header must be set"
    );
    assert!(
        !http_api
            .headers()
            .contains_key(header::STRICT_TRANSPORT_SECURITY),
        "HSTS must not be emitted over plain HTTP"
    );

    // HTTPS (X-Forwarded-Proto: https) on /auth/session includes HSTS + Cache-Control: no-store.
    let https_auth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/auth/session")
                .header("x-forwarded-proto", "https")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build https auth req"),
        )
        .await
        .expect("https auth req");
    assert_eq!(https_auth.status(), StatusCode::OK);
    assert_eq!(
        https_auth
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert!(
        https_auth
            .headers()
            .get(header::STRICT_TRANSPORT_SECURITY)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("max-age=")),
        "HSTS must be set when X-Forwarded-Proto is https"
    );

    // SPA root over HTTPS preserves SPA CSP hashes + adds Permissions-Policy and HSTS.
    let https_spa = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header("x-forwarded-proto", "https")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build https spa req"),
        )
        .await
        .expect("https spa req");
    assert_eq!(https_spa.status(), StatusCode::OK);
    assert!(https_spa.headers().contains_key("permissions-policy"));
    assert!(
        https_spa
            .headers()
            .contains_key(header::STRICT_TRANSPORT_SECURITY)
    );
    assert_eq!(
        https_spa
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-cache")
    );
}

#[tokio::test]
async fn basic_auth_can_be_disabled_via_config_while_session_auth_still_works() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("no-basic.db");
    let store = Store::connect(&format!("sqlite://{}", db_path.display()))
        .await
        .expect("connect sqlite");
    let state = AppState::new(store, test_auth()).with_basic_auth_enabled(false);
    let app = build_router(state);

    // Basic auth is rejected with 401 and no WWW-Authenticate: Basic challenge.
    let basic_rejected = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(
                    header::AUTHORIZATION,
                    basic_header("owner-admin", "owner-password-123"),
                )
                .body(Body::empty())
                .expect("build basic req"),
        )
        .await
        .expect("basic req");
    assert_eq!(basic_rejected.status(), StatusCode::UNAUTHORIZED);
    assert!(
        !basic_rejected
            .headers()
            .contains_key(header::WWW_AUTHENTICATE)
    );

    // Session cookie login still works cleanly.
    let (tok, _, sess) =
        login_session(&app, "owner-admin", "owner-password-123", "10.4.0.1", false).await;
    assert_eq!(sess.role, Role::Owner);
    let ok_fleet = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/fleet")
                .header(header::COOKIE, format!("{SESSION_COOKIE_NAME}={tok}"))
                .body(Body::empty())
                .expect("build fleet req"),
        )
        .await
        .expect("fleet req");
    assert_eq!(ok_fleet.status(), StatusCode::OK);
}

#[tokio::test]
async fn audit_log_records_instance_mutations_and_supports_filters() {
    let (_dir, _state, app) = security_test_app().await;
    let before_ts = Utc::now();
    let (node_id, created) = seed_node_and_managed_instance(&app).await;
    let inst_id = created.instance.id.0.clone();
    let owner_basic = basic_header("owner-admin", "owner-password-123");
    let webapp_password = created
        .webapp
        .as_ref()
        .map(|w| w.password.clone())
        .expect("webapp password generated");

    // PATCH resources (spec-only)
    let patch_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!("/api/v1/instances/{inst_id}/resources"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::from(
                    serde_json::to_vec(&UpdateInstanceResourcesRequest {
                        pids_limit: Some(640),
                        ..Default::default()
                    })
                    .expect("encode patch"),
                ))
                .expect("build patch"),
        )
        .await
        .expect("patch resources");
    assert_eq!(patch_resp.status(), StatusCode::OK);

    // Enqueue + complete resources/apply, update, export, and stop so every mutation action is audited.
    let hb = sample_heartbeat(node_id, "node-sec-1");
    let mutation_steps: Vec<(&str, String, Vec<u8>)> = vec![
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/resources/apply"),
            serde_json::to_vec(&UpdateInstanceResourcesRequest {
                memory_bytes: Some(4 * 1024 * 1024 * 1024),
                ..Default::default()
            })
            .expect("encode apply"),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/update"),
            serde_json::to_vec(&UpdateInstanceRequest {
                image: "ghcr.io/hermes/hermes-desktop:v2".to_owned(),
            })
            .expect("encode update"),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/remove"),
            serde_json::to_vec(&RemoveInstanceRequest {
                mode: RemoveMode::Export,
                delete_data: false,
            })
            .expect("encode export"),
        ),
        (
            "POST",
            format!("/api/v1/instances/{inst_id}/actions"),
            serde_json::to_vec(&InstanceActionRequest {
                action: InstanceAction::Stop,
            })
            .expect("encode stop"),
        ),
    ];

    for (method, path, body) in mutation_steps {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(&path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, &owner_basic)
                    .body(Body::from(body))
                    .expect("build mutation"),
            )
            .await
            .expect("call mutation");
        assert_eq!(resp.status(), StatusCode::ACCEPTED, "{method} {path}");
        let parsed: serde_json::Value =
            serde_json::from_slice(&body_bytes(resp).await).expect("parse job resp");
        let job_id = parsed["job"]["id"].as_str().expect("job.id").to_owned();

        // Claim and finish job so next mutation can run cleanly.
        let _ = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/agents/heartbeat")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, "Bearer agent-token-sec")
                    .body(Body::from(serde_json::to_vec(&hb).expect("encode hb")))
                    .expect("build claim"),
            )
            .await
            .expect("claim");
        let done = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1/agents/jobs/{job_id}/result"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, "Bearer agent-token-sec")
                    .body(Body::from(
                        serde_json::to_vec(&JobResultRequest {
                            node_id,
                            status: JobResultStatus::Succeeded,
                            result: None,
                            error: None,
                        })
                        .expect("encode result"),
                    ))
                    .expect("build result"),
            )
            .await
            .expect("complete");
        assert_eq!(done.status(), StatusCode::OK);
    }

    // Query GET /api/v1/audit with since + limit + offset.
    let since_param = before_ts.to_rfc3339_opts(SecondsFormat::Micros, true);
    let audit_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/audit?limit=100&offset=0&since={since_param}"
                ))
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build audit query"),
        )
        .await
        .expect("audit query");
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let raw_audit = body_bytes(audit_resp).await;
    let raw_text = String::from_utf8(raw_audit.clone()).expect("utf8 audit");
    assert!(
        !raw_text.contains(&webapp_password),
        "audit log must never store or leak webapp passwords"
    );

    let audit: AuditLogResponse = serde_json::from_slice(&raw_audit).expect("parse audit");
    let actions: Vec<&str> = audit.events.iter().map(|e| e.action.as_str()).collect();
    for expected_action in [
        "instance.create",
        "instance.resources.update",
        "instance.resources.apply",
        "instance.update",
        "instance.export",
        "instance.stop",
    ] {
        assert!(
            actions.contains(&expected_action),
            "audit missing {expected_action}; got {actions:?}"
        );
    }

    // Pagination limit/offset and validation checks.
    let page = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?limit=2&offset=1")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build page query"),
        )
        .await
        .expect("page query");
    assert_eq!(page.status(), StatusCode::OK);
    let page_body: AuditLogResponse =
        serde_json::from_slice(&body_bytes(page).await).expect("parse page");
    assert_eq!(page_body.events.len(), 2);
    assert_eq!(page_body.limit, 2);
    assert_eq!(page_body.offset, 1);

    let bad_since = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?since=not-a-timestamp")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build bad since"),
        )
        .await
        .expect("bad since");
    assert_eq!(bad_since.status(), StatusCode::BAD_REQUEST);

    let bad_limit = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/audit?limit=0")
                .header(header::AUTHORIZATION, &owner_basic)
                .body(Body::empty())
                .expect("build bad limit"),
        )
        .await
        .expect("bad limit");
    assert_eq!(bad_limit.status(), StatusCode::BAD_REQUEST);
}
