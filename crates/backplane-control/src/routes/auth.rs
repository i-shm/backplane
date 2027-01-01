//! Admin session authentication routes (`POST /auth/login`, `POST /auth/logout`,
//! `GET /auth/session`, and owner-only `POST /auth/sessions/{id}/revoke`).

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, RETRY_AFTER, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use backplane_domain::{
    ApiErrorBody, AuditOutcome, AuthMethod, LoginRequest, OkResponse, SessionInfo,
};
use chrono::Utc;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{
    AuthContext, ClientIp, build_clear_session_cookie, build_session_cookie, extract_client_ip,
    is_https_request, parse_session_cookie, verify_user_credentials,
};
use crate::crypto::{derive_csrf_token, generate_session_token, sha256_hex};
use crate::db::{AuditEventInput, NewSessionInput};
use crate::error::{ApiError, StoreError};

/// Authenticates a console/API user with username and password, rotating any existing session
/// cookie, setting a fresh `HttpOnly` `backplane_session` cookie, and returning session metadata
/// plus the session-bound CSRF token.
#[utoipa::path(
    post,
    path = "/auth/login",
    tag = "auth",
    operation_id = "postAuthLogin",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "Authenticated session created; Set-Cookie sets backplane_session", body = SessionInfo),
        (status = 400, description = "Invalid login payload", body = ApiErrorBody),
        (status = 401, description = "Invalid credentials", body = ApiErrorBody),
        (status = 429, description = "Too many failed login attempts; check Retry-After header", body = ApiErrorBody),
        (status = 500, description = "Internal server error", body = ApiErrorBody)
    )
)]
pub async fn post_login(
    State(state): State<AppState>,
    client_ip_ext: Option<Extension<ClientIp>>,
    headers: HeaderMap,
    uri: Uri,
    payload: Result<Json<LoginRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(request) =
        payload.map_err(|err| ApiError::bad_request("invalid_json", err.body_text()))?;

    let username = request.username.trim().to_owned();
    if username.is_empty() || request.password.is_empty() {
        return Err(ApiError::bad_request(
            "invalid_credentials",
            "username and password must not be empty",
        ));
    }

    let client_ip = match client_ip_ext {
        Some(Extension(ClientIp(ip))) => ip,
        None => extract_client_ip(&headers, None),
    };
    let now = Utc::now();

    if let Some(retry_after_secs) = state.login_limiter.check_locked(&client_ip, &username, now) {
        state
            .record_audit(AuditEventInput {
                at: now,
                actor: username,
                role: None,
                action: "auth.login".to_owned(),
                target: None,
                outcome: AuditOutcome::LockedOut,
                ip: Some(client_ip),
                details: Some(serde_json::json!({
                    "retry_after_secs": retry_after_secs
                })),
            })
            .await;

        let mut resp = ApiError::too_many_requests(
            "too many failed login attempts; retry after lockout expires",
        )
        .into_response();
        if let Ok(val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
            resp.headers_mut().insert(RETRY_AFTER, val);
        }
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return Ok(resp);
    }

    let verified = verify_user_credentials(&state, &username, &request.password).await?;
    let Some((canonical_user, role)) = verified else {
        let (failures, locked_retry) =
            state
                .login_limiter
                .record_failure(&client_ip, &username, now);
        state
            .record_audit(AuditEventInput {
                at: now,
                actor: username,
                role: None,
                action: "auth.login".to_owned(),
                target: None,
                outcome: AuditOutcome::Failure,
                ip: Some(client_ip),
                details: Some(serde_json::json!({
                    "reason": "invalid_credentials",
                    "failures": failures,
                    "locked_out": locked_retry.is_some()
                })),
            })
            .await;
        return Err(ApiError::unauthorized("invalid username or password"));
    };

    state.login_limiter.record_success(&client_ip, &username);

    // Rotate any prior session cookie presented on the login request.
    if let Some(old_raw_token) = parse_session_cookie(&headers) {
        let old_hash = sha256_hex(old_raw_token.as_bytes());
        let _ = state.store.revoke_session_by_hash(&old_hash, now).await?;
    }

    let session_id = Uuid::new_v4().to_string();
    let raw_token = generate_session_token();
    let token_hash = sha256_hex(raw_token.as_bytes());
    let expires_at = now + state.session_absolute_ttl;
    let idle_expires_at = (now + state.session_idle_ttl).min(expires_at);

    state
        .store
        .create_session(&NewSessionInput {
            id: session_id.clone(),
            token_hash,
            user: canonical_user.clone(),
            role,
            created_at: now,
            expires_at,
        })
        .await?;

    let csrf_token = derive_csrf_token(&raw_token);
    let secure = is_https_request(&headers, &uri);
    let cookie_value = build_session_cookie(
        &raw_token,
        state.session_absolute_ttl.num_seconds(),
        secure,
    );

    state
        .record_audit(AuditEventInput {
            at: now,
            actor: canonical_user.clone(),
            role: Some(role),
            action: "auth.login".to_owned(),
            target: Some(session_id.clone()),
            outcome: AuditOutcome::Success,
            ip: Some(client_ip),
            details: Some(serde_json::json!({ "auth_method": AuthMethod::Session.as_str() })),
        })
        .await;

    let body = SessionInfo {
        session_id: Some(session_id),
        user: canonical_user,
        role,
        auth_method: AuthMethod::Session,
        csrf_token: Some(csrf_token),
        created_at: Some(now),
        expires_at: Some(expires_at),
        idle_expires_at: Some(idle_expires_at),
    };

    let mut resp = (StatusCode::OK, Json(body)).into_response();
    if let Ok(cookie_header) = HeaderValue::from_str(&cookie_value) {
        resp.headers_mut().insert(SET_COOKIE, cookie_header);
    }
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

/// Returns details of the currently authenticated session, including the session-bound CSRF token
/// when authenticated by the `backplane_session` cookie.
#[utoipa::path(
    get,
    path = "/auth/session",
    tag = "auth",
    operation_id = "getAuthSession",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    responses(
        (status = 200, description = "Current authenticated session metadata and CSRF token", body = SessionInfo),
        (status = 401, description = "Unauthenticated or expired session", body = ApiErrorBody)
    )
)]
pub async fn get_session(Extension(auth): Extension<AuthContext>) -> Json<SessionInfo> {
    Json(auth.to_session_info())
}

/// Logs out the current authenticated session, revoking the backing `admin_sessions` record (when
/// cookie-authenticated) and clearing the `backplane_session` cookie.
#[utoipa::path(
    post,
    path = "/auth/logout",
    tag = "auth",
    operation_id = "postAuthLogout",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    responses(
        (status = 200, description = "Session revoked and cookie cleared", body = OkResponse),
        (status = 401, description = "Unauthenticated or expired session", body = ApiErrorBody),
        (status = 403, description = "Missing/invalid CSRF token or mismatched Origin", body = ApiErrorBody)
    )
)]
pub async fn post_logout(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Response, ApiError> {
    let now = Utc::now();
    if let Some(session_id) = &auth.session_id {
        match state.store.revoke_session_by_id(session_id, now).await {
            Ok(_) | Err(StoreError::SessionNotFound { .. }) => {}
            Err(err) => return Err(ApiError::from(err)),
        }
    }

    state
        .record_audit(AuditEventInput {
            at: now,
            actor: auth.user,
            role: Some(auth.role),
            action: "auth.logout".to_owned(),
            target: auth.session_id,
            outcome: AuditOutcome::Success,
            ip: Some(auth.client_ip),
            details: Some(serde_json::json!({ "auth_method": auth.auth_method.as_str() })),
        })
        .await;

    let secure = is_https_request(&headers, &uri);
    let clear_cookie = build_clear_session_cookie(secure);

    let mut resp = (StatusCode::OK, Json(OkResponse::ok())).into_response();
    if let Ok(cookie_header) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(SET_COOKIE, cookie_header);
    }
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

/// Revokes a specific admin session by ID (`owner` role only).
#[utoipa::path(
    post,
    path = "/auth/sessions/{id}/revoke",
    tag = "auth",
    operation_id = "postAuthRevokeSession",
    security(("sessionCookie" = []), ("basicAuth" = [])),
    params(
        ("id" = String, Path, description = "Session identifier to revoke")
    ),
    responses(
        (status = 200, description = "Target session revoked", body = OkResponse),
        (status = 401, description = "Unauthenticated or expired session", body = ApiErrorBody),
        (status = 403, description = "Insufficient permissions, invalid CSRF token, or mismatched Origin", body = ApiErrorBody),
        (status = 404, description = "Session not found", body = ApiErrorBody)
    )
)]
pub async fn post_revoke_session(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path(id): Path<String>,
) -> Result<Json<OkResponse>, ApiError> {
    let now = Utc::now();
    let newly_revoked = state.store.revoke_session_by_id(&id, now).await?;

    state
        .record_audit(AuditEventInput {
            at: now,
            actor: auth.user,
            role: Some(auth.role),
            action: "auth.session_revoke".to_owned(),
            target: Some(id),
            outcome: AuditOutcome::Success,
            ip: Some(auth.client_ip),
            details: Some(serde_json::json!({ "newly_revoked": newly_revoked })),
        })
        .await;

    Ok(Json(OkResponse::ok()))
}
