//! Session cookie, legacy HTTP Basic, per-node HMAC + legacy Bearer agent authentication,
//! nonce replay cache, CSRF/Origin validation, RBAC authorization, and in-memory login rate limiting.

use std::collections::HashMap;
use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, COOKIE, HOST, ORIGIN, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use backplane_domain::{
    AGENT_HEADER_NODE, AGENT_HEADER_NONCE, AGENT_HEADER_SIGNATURE, AGENT_HEADER_TIMESTAMP,
    AGENT_NONCE_DEFAULT_TTL_SECS, AGENT_NONCE_MIN_TTL_SECS, AGENT_TIMESTAMP_SKEW_SECS,
    AuditOutcome, AuthMethod, NodeId, Permission, Role, SessionInfo,
    sign_agent_request_with_secret_hash,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

use crate::AppState;
use crate::crypto::{constant_time_eq, derive_csrf_token, sha256_hex, verify_password};
use crate::db::AuditEventInput;
use crate::error::{ApiError, StoreError};

/// Cookie name used to transmit the admin session token.
pub const SESSION_COOKIE_NAME: &str = "backplane_session";

/// HTTP request header carrying the session-bound CSRF token on cookie-authenticated writes.
pub const CSRF_HEADER_NAME: &str = "x-csrf-token";

/// Default absolute admin session lifetime in seconds (12 hours).
pub const SESSION_ABSOLUTE_TTL_SECS: i64 = 12 * 60 * 60;

/// Default sliding idle admin session timeout in seconds (30 minutes).
pub const SESSION_IDLE_TTL_SECS: i64 = 30 * 60;

/// Default consecutive failed login attempts before temporary lockout (5 failures).
pub const DEFAULT_MAX_LOGIN_FAILURES: u32 = 5;

/// Default login lockout duration in seconds (15 minutes).
pub const DEFAULT_LOGIN_LOCKOUT_SECS: i64 = 15 * 60;

const MAX_RATE_LIMIT_ENTRIES: usize = 10_000;
const MAX_NONCE_CACHE_ENTRIES: usize = 50_000;
const MAX_AGENT_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_AGENT_NONCE_LEN: usize = 128;
const BASIC_AUTH_CHALLENGE: &str = "Basic realm=\"Backplane\"";
const BEARER_AUTH_CHALLENGE: &str = "Bearer realm=\"Backplane\"";
const AGENT_API_PREFIX: &str = "/api/v1/agents/";
const HEALTHZ_PATH: &str = "/healthz";
const AUTH_LOGIN_PATH: &str = "/auth/login";

/// Request extension storing the observed client IP address for downstream handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientIp(pub String);

/// Authenticated node agent identity injected into request extensions by [`require_agent_auth`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAuthContext {
    /// Bound node UUID when authenticated with a per-node HMAC credential (`None` for legacy
    /// shared global Bearer token fallback).
    pub node_id: Option<NodeId>,
    /// Credential token ID when authenticated with a per-node HMAC credential.
    pub credential_id: Option<String>,
    /// Authentication mode (`"per_node_hmac"` or `"legacy_bearer"`).
    pub auth_mode: &'static str,
    /// Observed client IP address (or `"unknown"`).
    pub client_ip: String,
}

/// Thread-safe in-memory replay cache tracking recently observed `(node_id, nonce)` pairs for
/// signed `/api/v1/agents/*` requests with a minimum TTL of 120 seconds (default 180 seconds).
type AgentNonceKey = (NodeId, String);
type AgentNonceMap = HashMap<AgentNonceKey, DateTime<Utc>>;

/// In-memory replay cache for signed per-node agent requests.
#[derive(Debug, Clone)]
pub struct AgentNonceCache {
    ttl: Duration,
    entries: Arc<Mutex<AgentNonceMap>>,
}

impl Default for AgentNonceCache {
    fn default() -> Self {
        Self::new(Duration::seconds(AGENT_NONCE_DEFAULT_TTL_SECS))
    }
}

impl AgentNonceCache {
    /// Creates an [`AgentNonceCache`] enforcing at least [`AGENT_NONCE_MIN_TTL_SECS`] (120s) TTL.
    #[must_use]
    pub fn new(ttl: Duration) -> Self {
        let min_ttl = Duration::seconds(AGENT_NONCE_MIN_TTL_SECS);
        Self {
            ttl: ttl.max(min_ttl),
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Returns the effective nonce retention TTL.
    #[must_use]
    pub const fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Atomically checks whether `(node_id, nonce)` is already cached and unexpired at `now`.
    ///
    /// Returns `true` when the nonce is fresh and has been recorded until `now + ttl`, or `false`
    /// when it is a replay within its retention window.
    #[must_use]
    pub fn check_and_record(&self, node_id: NodeId, nonce: &str, now: DateTime<Utc>) -> bool {
        let key = (node_id, nonce.to_owned());
        let mut guard = self
            .entries
            .lock()
            .expect("agent nonce cache lock poisoned");

        if let Some(&expires_at) = guard.get(&key) {
            if expires_at > now {
                return false;
            }
            guard.remove(&key);
        }

        if guard.len() >= MAX_NONCE_CACHE_ENTRIES {
            guard.retain(|_, &mut expires_at| expires_at > now);
            if guard.len() >= MAX_NONCE_CACHE_ENTRIES {
                let mut by_expiry: Vec<((NodeId, String), DateTime<Utc>)> =
                    guard.iter().map(|(k, &v)| (k.clone(), v)).collect();
                by_expiry.sort_by_key(|(_, exp)| *exp);
                let evict_count = (MAX_NONCE_CACHE_ENTRIES / 10).max(1);
                for (old_key, _) in by_expiry.into_iter().take(evict_count) {
                    guard.remove(&old_key);
                }
            }
        }

        guard.insert(key, now + self.ttl);
        true
    }
}

/// Authenticated principal context injected into request extensions by [`require_console_auth`].
#[derive(Clone, PartialEq, Eq)]
pub struct AuthContext {
    /// Authenticated username.
    pub user: String,
    /// Effective RBAC role.
    pub role: Role,
    /// Authentication mechanism (`session` or `basic`).
    pub auth_method: AuthMethod,
    /// Opaque session identifier when authenticated via session cookie.
    pub session_id: Option<String>,
    /// Session-bound CSRF token when authenticated via session cookie.
    pub csrf_token: Option<String>,
    /// Session creation timestamp when authenticated via session cookie.
    pub created_at: Option<DateTime<Utc>>,
    /// Session absolute expiration timestamp when authenticated via session cookie.
    pub expires_at: Option<DateTime<Utc>>,
    /// Sliding idle expiration timestamp when authenticated via session cookie.
    pub idle_expires_at: Option<DateTime<Utc>>,
    /// Observed client IP address (or `"unknown"`).
    pub client_ip: String,
}

impl AuthContext {
    /// Converts this authenticated context into a wire [`SessionInfo`] payload.
    #[must_use]
    pub fn to_session_info(&self) -> SessionInfo {
        SessionInfo {
            session_id: self.session_id.clone(),
            user: self.user.clone(),
            role: self.role,
            auth_method: self.auth_method,
            csrf_token: self.csrf_token.clone(),
            created_at: self.created_at,
            expires_at: self.expires_at,
            idle_expires_at: self.idle_expires_at,
        }
    }
}

impl fmt::Debug for AuthContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthContext")
            .field("user", &self.user)
            .field("role", &self.role)
            .field("auth_method", &self.auth_method)
            .field("session_id", &self.session_id)
            .field(
                "csrf_token",
                &self.csrf_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("idle_expires_at", &self.idle_expires_at)
            .field("client_ip", &self.client_ip)
            .finish()
    }
}

#[derive(Debug, Clone)]
struct LoginFailureEntry {
    failures: u32,
    window_started_at: DateTime<Utc>,
    locked_until: Option<DateTime<Utc>>,
}

/// Thread-safe in-memory per-(IP, username) login failure counter and lockout limiter.
#[derive(Debug, Clone)]
pub struct LoginRateLimiter {
    max_failures: u32,
    lockout_duration: Duration,
    entries: Arc<Mutex<HashMap<(String, String), LoginFailureEntry>>>,
}

impl Default for LoginRateLimiter {
    fn default() -> Self {
        Self::new(
            DEFAULT_MAX_LOGIN_FAILURES,
            Duration::seconds(DEFAULT_LOGIN_LOCKOUT_SECS),
        )
    }
}

impl LoginRateLimiter {
    /// Creates a new [`LoginRateLimiter`] with explicit failure threshold and lockout duration.
    #[must_use]
    pub fn new(max_failures: u32, lockout_duration: Duration) -> Self {
        Self {
            max_failures: max_failures.max(1),
            lockout_duration,
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Returns `Some(retry_after_secs)` if `(ip, username)` is currently locked out at `now`.
    #[must_use]
    pub fn check_locked(&self, ip: &str, username: &str, now: DateTime<Utc>) -> Option<i64> {
        let key = rate_limit_key(ip, username);
        let mut guard = self
            .entries
            .lock()
            .expect("login rate limiter lock poisoned");
        let entry = guard.get_mut(&key)?;

        if let Some(until) = entry.locked_until {
            if now < until {
                return Some((until - now).num_seconds().max(1));
            }
            guard.remove(&key);
            return None;
        }

        if now.signed_duration_since(entry.window_started_at) >= self.lockout_duration {
            guard.remove(&key);
        }

        None
    }

    /// Records a failed login attempt for `(ip, username)`.
    ///
    /// Returns `(failure_count, Some(retry_after_secs))` when the attempt reaches the lockout
    /// threshold and activates the lockout window.
    #[must_use]
    pub fn record_failure(
        &self,
        ip: &str,
        username: &str,
        now: DateTime<Utc>,
    ) -> (u32, Option<i64>) {
        let key = rate_limit_key(ip, username);
        let mut guard = self
            .entries
            .lock()
            .expect("login rate limiter lock poisoned");

        if guard.len() >= MAX_RATE_LIMIT_ENTRIES && !guard.contains_key(&key) {
            let window = self.lockout_duration;
            guard.retain(|_, entry| match entry.locked_until {
                Some(until) => now < until,
                None => now.signed_duration_since(entry.window_started_at) < window,
            });
            if guard.len() >= MAX_RATE_LIMIT_ENTRIES {
                guard.clear();
            }
        }

        let entry = guard.entry(key).or_insert_with(|| LoginFailureEntry {
            failures: 0,
            window_started_at: now,
            locked_until: None,
        });

        let expired_lock = entry.locked_until.is_some_and(|until| now >= until);
        let expired_window = entry.locked_until.is_none()
            && now.signed_duration_since(entry.window_started_at) >= self.lockout_duration;
        if expired_lock || expired_window {
            entry.failures = 0;
            entry.window_started_at = now;
            entry.locked_until = None;
        }

        entry.failures = entry.failures.saturating_add(1);
        if entry.failures >= self.max_failures {
            let until = now + self.lockout_duration;
            entry.locked_until = Some(until);
            let retry_after = self.lockout_duration.num_seconds().max(1);
            return (entry.failures, Some(retry_after));
        }

        (entry.failures, None)
    }

    /// Clears failure and lockout tracking for `(ip, username)` after a successful login.
    pub fn record_success(&self, ip: &str, username: &str) {
        let key = rate_limit_key(ip, username);
        let mut guard = self
            .entries
            .lock()
            .expect("login rate limiter lock poisoned");
        guard.remove(&key);
    }
}

fn rate_limit_key(ip: &str, username: &str) -> (String, String) {
    (ip.trim().to_owned(), username.trim().to_ascii_lowercase())
}

/// Middleware enforcing session cookie (preferred) or legacy HTTP Basic authentication across the
/// web console, static assets, and non-exempt API routes.
///
/// Exempt paths:
/// - `GET /healthz` (exact path and method)
/// - `/api/v1/agents/*` (without `..` traversal segments; authenticated via [`require_agent_bearer`])
/// - `POST /auth/login` (public credential login endpoint with rate limiting)
///
/// For state-changing HTTP methods authenticated by the `backplane_session` cookie, this middleware
/// also enforces:
/// 1. `Origin` header validation when `Origin` is present (rejecting mismatches with `403`).
/// 2. Session-bound `X-CSRF-Token` verification in constant time (rejecting missing/invalid tokens
///    with `403`).
///
/// Legacy HTTP Basic authentication (when enabled via `AppState::allow_basic_auth`) is exempt from
/// CSRF and Origin checks for machine/automation clients.
pub async fn require_console_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let client_ip = extract_client_ip_from_request(&request);
    request.extensions_mut().insert(ClientIp(client_ip.clone()));

    if is_console_auth_exempt(request.method(), request.uri().path()) {
        return next.run(request).await;
    }

    let now = Utc::now();

    if let Some(raw_token) = parse_session_cookie(request.headers()) {
        let token_hash = sha256_hex(raw_token.as_bytes());
        let session = match state
            .store
            .validate_and_touch_session(&token_hash, now, state.session_idle_ttl)
            .await
        {
            Ok(Some(session)) => session,
            Ok(None) => return unauthorized_response(state.allow_basic_auth),
            Err(err) => return ApiError::from(err).into_response(),
        };

        let expected_csrf = derive_csrf_token(&raw_token);
        let idle_expires_at =
            (session.last_seen_at + state.session_idle_ttl).min(session.expires_at);
        let auth_ctx = AuthContext {
            user: session.user,
            role: session.role,
            auth_method: AuthMethod::Session,
            session_id: Some(session.id),
            csrf_token: Some(expected_csrf.clone()),
            created_at: Some(session.created_at),
            expires_at: Some(session.expires_at),
            idle_expires_at: Some(idle_expires_at),
            client_ip: client_ip.clone(),
        };

        if is_state_changing_method(request.method()) {
            if let Err(reason) = validate_origin_for_write(request.headers(), request.uri()) {
                let target = format!("{} {}", request.method(), request.uri().path());
                state
                    .record_audit(AuditEventInput {
                        at: now,
                        actor: auth_ctx.user.clone(),
                        role: Some(auth_ctx.role),
                        action: "security.origin_rejected".to_owned(),
                        target: Some(target),
                        outcome: AuditOutcome::Denied,
                        ip: Some(client_ip),
                        details: Some(serde_json::json!({ "reason": reason })),
                    })
                    .await;
                return ApiError::forbidden("origin_mismatch", reason).into_response();
            }

            let provided_csrf = request
                .headers()
                .get(CSRF_HEADER_NAME)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .unwrap_or("");
            if provided_csrf.is_empty()
                || !constant_time_eq(provided_csrf.as_bytes(), expected_csrf.as_bytes())
            {
                let target = format!("{} {}", request.method(), request.uri().path());
                state
                    .record_audit(AuditEventInput {
                        at: now,
                        actor: auth_ctx.user.clone(),
                        role: Some(auth_ctx.role),
                        action: "security.csrf_rejected".to_owned(),
                        target: Some(target),
                        outcome: AuditOutcome::Denied,
                        ip: Some(client_ip),
                        details: Some(serde_json::json!({
                            "reason": "missing or invalid X-CSRF-Token header"
                        })),
                    })
                    .await;
                return ApiError::forbidden(
                    "csrf_invalid",
                    "valid X-CSRF-Token header required for cookie-authenticated write requests",
                )
                .into_response();
            }
        }

        request.extensions_mut().insert(auth_ctx);
        return next.run(request).await;
    }

    if state.allow_basic_auth {
        let parsed_basic = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(parse_basic_header);

        if let Some((user, pass)) = parsed_basic {
            match verify_user_credentials(&state, &user, &pass).await {
                Ok(Some((canonical_user, role))) => {
                    let auth_ctx = AuthContext {
                        user: canonical_user,
                        role,
                        auth_method: AuthMethod::Basic,
                        session_id: None,
                        csrf_token: None,
                        created_at: None,
                        expires_at: None,
                        idle_expires_at: None,
                        client_ip,
                    };
                    request.extensions_mut().insert(auth_ctx);
                    return next.run(request).await;
                }
                Ok(None) => return unauthorized_response(state.allow_basic_auth),
                Err(err) => return ApiError::from(err).into_response(),
            }
        }
    }

    unauthorized_response(state.allow_basic_auth)
}

/// Route-level RBAC middleware enforcing that the authenticated [`AuthContext`] holds the required
/// [`Permission`].
///
/// Denials return `403 Forbidden` (`ApiError { code: "forbidden" }`) and append a `rbac.denied`
/// event to `audit_events`.
pub async fn require_permission(
    State((state, permission)): State<(AppState, Permission)>,
    request: Request,
    next: Next,
) -> Response {
    let Some(auth) = request.extensions().get::<AuthContext>().cloned() else {
        return unauthorized_response(state.allow_basic_auth);
    };

    if !auth.role.can(permission) {
        let target = format!("{} {}", request.method(), request.uri().path());
        state
            .record_audit(AuditEventInput {
                at: Utc::now(),
                actor: auth.user.clone(),
                role: Some(auth.role),
                action: "rbac.denied".to_owned(),
                target: Some(target),
                outcome: AuditOutcome::Denied,
                ip: Some(auth.client_ip),
                details: Some(serde_json::json!({
                    "required_permission": permission.as_str()
                })),
            })
            .await;

        return ApiError::forbidden(
            "forbidden",
            format!(
                "role '{}' does not have '{}' permission",
                auth.role, permission
            ),
        )
        .into_response();
    }

    next.run(request).await
}

/// Middleware enforcing per-node HMAC-SHA256 authentication (`X-Backplane-Node`,
/// `X-Backplane-Timestamp`, `X-Backplane-Nonce`, `X-Backplane-Signature`) for `/api/v1/agents/*`,
/// with optional legacy global Bearer token fallback (`BACKPLANE_ALLOW_LEGACY_AGENT_TOKEN`).
///
/// If any `X-Backplane-*` header is present on the request, per-node HMAC verification is always
/// enforced and never silently falls back to the legacy Bearer token.
///
/// On success, inserts [`AgentAuthContext`] into request extensions for downstream node-binding
/// checks in heartbeat and job-result handlers. Every failure records an `agent.auth.failure`
/// audit event without logging secrets or signatures.
pub async fn require_agent_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let client_ip = request
        .extensions()
        .get::<ClientIp>()
        .map(|ip| ip.0.clone())
        .unwrap_or_else(|| extract_client_ip_from_request(&request));
    let method_str = request.method().as_str().to_owned();
    let path_only = request.uri().path().to_owned();
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(axum::http::uri::PathAndQuery::as_str)
        .unwrap_or(path_only.as_str())
        .to_owned();
    let audit_target = format!("{method_str} {path_only}");
    let now = Utc::now();

    let has_per_node_headers = has_any_agent_hmac_header(request.headers());

    if has_per_node_headers {
        let parsed = match parse_agent_hmac_headers(request.headers()) {
            Ok(headers) => headers,
            Err((code, reason)) => {
                record_agent_auth_failure(
                    &state,
                    AgentAuthFailureAudit {
                        at: now,
                        actor: "agent:unknown".to_owned(),
                        target: audit_target,
                        outcome: AuditOutcome::Failure,
                        client_ip,
                        details: serde_json::json!({
                            "auth_mode": "per_node_hmac",
                            "reason": code,
                            "detail": reason,
                        }),
                    },
                )
                .await;
                return ApiError::new(StatusCode::UNAUTHORIZED, code, reason).into_response();
            }
        };

        let actor = format!("node:{}", parsed.node_id);
        let now_secs = now.timestamp();
        let skew = now_secs.abs_diff(parsed.timestamp);
        if skew > AGENT_TIMESTAMP_SKEW_SECS {
            record_agent_auth_failure(
                &state,
                AgentAuthFailureAudit {
                    at: now,
                    actor,
                    target: audit_target,
                    outcome: AuditOutcome::Failure,
                    client_ip,
                    details: serde_json::json!({
                        "auth_mode": "per_node_hmac",
                        "node_id": parsed.node_id,
                        "reason": "timestamp_expired",
                        "skew_secs": skew,
                    }),
                },
            )
            .await;
            return ApiError::new(
                StatusCode::UNAUTHORIZED,
                "timestamp_expired",
                format!(
                    "X-Backplane-Timestamp is outside the allowed ±{AGENT_TIMESTAMP_SKEW_SECS}s window"
                ),
            )
            .into_response();
        }

        let (parts, body) = request.into_parts();
        let body_bytes = match to_bytes(body, MAX_AGENT_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(err) => {
                record_agent_auth_failure(
                    &state,
                    AgentAuthFailureAudit {
                        at: now,
                        actor,
                        target: audit_target,
                        outcome: AuditOutcome::Failure,
                        client_ip,
                        details: serde_json::json!({
                            "auth_mode": "per_node_hmac",
                            "node_id": parsed.node_id,
                            "reason": "body_read_failed",
                            "detail": err.to_string(),
                        }),
                    },
                )
                .await;
                return ApiError::bad_request(
                    "invalid_body",
                    "failed to read request body within size limit",
                )
                .into_response();
            }
        };

        let active_credentials = match state
            .store
            .list_active_node_credentials(parsed.node_id)
            .await
        {
            Ok(creds) => creds,
            Err(err) => return ApiError::from(err).into_response(),
        };

        if active_credentials.is_empty() {
            let revoked = state
                .store
                .has_revoked_node_credential(parsed.node_id)
                .await
                .unwrap_or(false);
            let reason_code = if revoked {
                "credential_revoked"
            } else {
                "credential_not_found"
            };
            record_agent_auth_failure(
                &state,
                AgentAuthFailureAudit {
                    at: now,
                    actor,
                    target: audit_target,
                    outcome: AuditOutcome::Denied,
                    client_ip,
                    details: serde_json::json!({
                        "auth_mode": "per_node_hmac",
                        "node_id": parsed.node_id,
                        "reason": reason_code,
                    }),
                },
            )
            .await;
            return ApiError::new(
                StatusCode::UNAUTHORIZED,
                reason_code,
                "node credential is missing, unknown, or revoked",
            )
            .into_response();
        }

        let provided_sig_lower = parsed.signature.to_ascii_lowercase();
        let matched = active_credentials.into_iter().find(|cred| {
            let expected = sign_agent_request_with_secret_hash(
                &cred.secret_hash,
                &method_str,
                &path_and_query,
                &parsed.timestamp_raw,
                &parsed.nonce,
                &body_bytes,
            );
            constant_time_eq(provided_sig_lower.as_bytes(), expected.as_bytes())
        });

        let Some(matched_cred) = matched else {
            record_agent_auth_failure(
                &state,
                AgentAuthFailureAudit {
                    at: now,
                    actor,
                    target: audit_target,
                    outcome: AuditOutcome::Failure,
                    client_ip,
                    details: serde_json::json!({
                        "auth_mode": "per_node_hmac",
                        "node_id": parsed.node_id,
                        "reason": "invalid_signature",
                    }),
                },
            )
            .await;
            return ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_signature",
                "X-Backplane-Signature verification failed",
            )
            .into_response();
        };

        if !state
            .agent_nonce_cache
            .check_and_record(parsed.node_id, &parsed.nonce, now)
        {
            record_agent_auth_failure(
                &state,
                AgentAuthFailureAudit {
                    at: now,
                    actor,
                    target: audit_target,
                    outcome: AuditOutcome::Denied,
                    client_ip,
                    details: serde_json::json!({
                        "auth_mode": "per_node_hmac",
                        "node_id": parsed.node_id,
                        "credential_id": matched_cred.id,
                        "reason": "nonce_replayed",
                    }),
                },
            )
            .await;
            return ApiError::conflict(
                "nonce_replayed",
                "X-Backplane-Nonce has already been used within the replay window",
            )
            .into_response();
        }

        if let Err(err) = state
            .store
            .touch_node_credential_last_used(&matched_cred.id, now)
            .await
        {
            tracing::warn!(
                error = %err,
                node_id = %parsed.node_id,
                credential_id = %matched_cred.id,
                "failed to update agent credential last_used_at"
            );
        }

        let mut rebuilt = Request::from_parts(parts, Body::from(body_bytes));
        rebuilt.extensions_mut().insert(AgentAuthContext {
            node_id: Some(parsed.node_id),
            credential_id: Some(matched_cred.id),
            auth_mode: "per_node_hmac",
            client_ip,
        });
        return next.run(rebuilt).await;
    }

    // Legacy global Bearer fallback path (only when no X-Backplane-* headers were supplied).
    let bearer = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_bearer_header);

    if !state.allow_legacy_agent_token {
        let (code, message) = if bearer.is_some() {
            (
                "legacy_agent_auth_disabled",
                "legacy global Bearer agent token is disabled; authenticate with per-node signed headers",
            )
        } else {
            (
                "unauthorized",
                "per-node agent signature headers required (X-Backplane-Node, X-Backplane-Timestamp, X-Backplane-Nonce, X-Backplane-Signature)",
            )
        };
        record_agent_auth_failure(
            &state,
            AgentAuthFailureAudit {
                at: now,
                actor: "agent:legacy".to_owned(),
                target: audit_target,
                outcome: AuditOutcome::Denied,
                client_ip,
                details: serde_json::json!({
                    "auth_mode": "legacy_bearer",
                    "reason": code,
                }),
            },
        )
        .await;
        return ApiError::new(StatusCode::UNAUTHORIZED, code, message).into_response();
    }

    let authorized = bearer.is_some_and(|token| {
        !state.auth.agent_token.is_empty()
            && constant_time_eq(token.as_bytes(), state.auth.agent_token.as_bytes())
    });

    if !authorized {
        let reason = if bearer.is_some() {
            "invalid_legacy_bearer"
        } else {
            "missing_agent_credentials"
        };
        record_agent_auth_failure(
            &state,
            AgentAuthFailureAudit {
                at: now,
                actor: "agent:legacy".to_owned(),
                target: audit_target,
                outcome: AuditOutcome::Failure,
                client_ip,
                details: serde_json::json!({
                    "auth_mode": "legacy_bearer",
                    "reason": reason,
                }),
            },
        )
        .await;
        let mut resp = ApiError::unauthorized("valid Bearer agent token required").into_response();
        resp.headers_mut().insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static(BEARER_AUTH_CHALLENGE),
        );
        *resp.status_mut() = StatusCode::UNAUTHORIZED;
        return resp;
    }

    request.extensions_mut().insert(AgentAuthContext {
        node_id: None,
        credential_id: None,
        auth_mode: "legacy_bearer",
        client_ip,
    });
    next.run(request).await
}

/// Backward-compatible alias for [`require_agent_auth`].
pub async fn require_agent_bearer(
    state: State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    require_agent_auth(state, request, next).await
}

struct ParsedAgentHmacHeaders {
    node_id: NodeId,
    timestamp: i64,
    timestamp_raw: String,
    nonce: String,
    signature: String,
}

fn has_any_agent_hmac_header(headers: &HeaderMap) -> bool {
    headers.contains_key(AGENT_HEADER_NODE)
        || headers.contains_key(AGENT_HEADER_TIMESTAMP)
        || headers.contains_key(AGENT_HEADER_NONCE)
        || headers.contains_key(AGENT_HEADER_SIGNATURE)
}

fn parse_agent_hmac_headers(
    headers: &HeaderMap,
) -> Result<ParsedAgentHmacHeaders, (&'static str, String)> {
    let node_raw = required_agent_header(headers, AGENT_HEADER_NODE, "X-Backplane-Node")?;
    let node_id = Uuid::parse_str(node_raw).map_err(|_| {
        (
            "invalid_node_id",
            format!("X-Backplane-Node '{node_raw}' is not a valid UUID"),
        )
    })?;

    let ts_raw = required_agent_header(headers, AGENT_HEADER_TIMESTAMP, "X-Backplane-Timestamp")?;
    let timestamp = ts_raw.parse::<i64>().map_err(|_| {
        (
            "invalid_timestamp",
            "X-Backplane-Timestamp must be a Unix epoch integer in seconds".to_owned(),
        )
    })?;

    let nonce = required_agent_header(headers, AGENT_HEADER_NONCE, "X-Backplane-Nonce")?;
    if nonce.len() > MAX_AGENT_NONCE_LEN
        || !nonce
            .bytes()
            .all(|b| b.is_ascii() && !b.is_ascii_control() && !b.is_ascii_whitespace())
    {
        return Err((
            "invalid_nonce",
            format!(
                "X-Backplane-Nonce must be 1..={MAX_AGENT_NONCE_LEN} printable non-whitespace ASCII characters"
            ),
        ));
    }

    let signature =
        required_agent_header(headers, AGENT_HEADER_SIGNATURE, "X-Backplane-Signature")?;
    if signature.len() != 64 || !signature.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err((
            "invalid_signature",
            "X-Backplane-Signature must be a 64-character hex HMAC-SHA256 digest".to_owned(),
        ));
    }

    Ok(ParsedAgentHmacHeaders {
        node_id,
        timestamp,
        timestamp_raw: ts_raw.to_owned(),
        nonce: nonce.to_owned(),
        signature: signature.to_owned(),
    })
}

fn required_agent_header<'a>(
    headers: &'a HeaderMap,
    name: &'static str,
    display_name: &'static str,
) -> Result<&'a str, (&'static str, String)> {
    let raw = headers
        .get(name)
        .ok_or_else(|| {
            (
                "unauthorized",
                format!("missing required header {display_name}"),
            )
        })?
        .to_str()
        .map_err(|_| {
            (
                "unauthorized",
                format!("header {display_name} must be valid UTF-8"),
            )
        })?
        .trim();
    if raw.is_empty() {
        return Err((
            "unauthorized",
            format!("header {display_name} must not be empty"),
        ));
    }
    Ok(raw)
}

struct AgentAuthFailureAudit {
    at: DateTime<Utc>,
    actor: String,
    target: String,
    outcome: AuditOutcome,
    client_ip: String,
    details: serde_json::Value,
}

async fn record_agent_auth_failure(state: &AppState, event: AgentAuthFailureAudit) {
    state
        .record_audit(AuditEventInput {
            at: event.at,
            actor: event.actor,
            role: None,
            action: "agent.auth.failure".to_owned(),
            target: Some(event.target),
            outcome: event.outcome,
            ip: Some(event.client_ip),
            details: Some(event.details),
        })
        .await;
}

/// Verifies `username` and `password` against the bootstrap owner, configured static users, and
/// active SQLite `admin_users` records.
///
/// # Errors
/// Returns [`StoreError`] if querying SQLite fails.
pub async fn verify_user_credentials(
    state: &AppState,
    username: &str,
    password: &str,
) -> Result<Option<(String, Role)>, StoreError> {
    let admin_user_ok = constant_time_eq(username.as_bytes(), state.auth.admin_user.as_bytes());
    let admin_pass_ok = constant_time_eq(password.as_bytes(), state.auth.admin_password.as_bytes());
    if admin_user_ok & admin_pass_ok {
        return Ok(Some((state.auth.admin_user.clone(), Role::Owner)));
    }

    for configured in &state.users {
        let u_ok = constant_time_eq(username.as_bytes(), configured.username.as_bytes());
        let p_ok = constant_time_eq(password.as_bytes(), configured.password.as_bytes());
        if u_ok & p_ok {
            return Ok(Some((configured.username.clone(), configured.role)));
        }
    }

    if let Some(db_user) = state
        .store
        .get_active_user(username)
        .await?
        .filter(|user| verify_password(password, &user.password_hash))
    {
        return Ok(Some((db_user.username, db_user.role)));
    }

    Ok(None)
}

/// Returns `true` when the incoming request arrived over HTTPS or behind a TLS-terminating proxy
/// indicating `https` via `X-Forwarded-Proto` or `Forwarded`.
#[must_use]
pub fn is_https_request(headers: &HeaderMap, uri: &Uri) -> bool {
    if uri
        .scheme_str()
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https"))
    {
        return true;
    }

    if let Some(first_proto) = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| raw.split(',').next())
        .map(str::trim)
    {
        if first_proto.eq_ignore_ascii_case("https") {
            return true;
        }
        if first_proto.eq_ignore_ascii_case("http") {
            return false;
        }
    }

    if let Some(first_hop) = headers
        .get("forwarded")
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| raw.split(',').next())
    {
        for pair in first_hop.split(';') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            let clean = value.trim().trim_matches('"');
            if key.trim().eq_ignore_ascii_case("proto") && clean.eq_ignore_ascii_case("https") {
                return true;
            }
        }
    }

    false
}

/// Extracts the `backplane_session` cookie value from request `Cookie` headers, if present and
/// non-empty.
#[must_use]
pub fn parse_session_cookie(headers: &HeaderMap) -> Option<String> {
    for header_value in headers.get_all(COOKIE) {
        let Ok(raw) = header_value.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let Some((name, val)) = part.trim().split_once('=') else {
                continue;
            };
            let token = val.trim();
            if name.trim() == SESSION_COOKIE_NAME && !token.is_empty() {
                return Some(token.to_owned());
            }
        }
    }
    None
}

/// Formats a `Set-Cookie` header value for the admin session cookie.
#[must_use]
pub fn build_session_cookie(token: &str, max_age_secs: i64, secure: bool) -> String {
    let max_age = max_age_secs.max(0);
    if secure {
        format!(
            "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={max_age}"
        )
    } else {
        format!(
            "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}"
        )
    }
}

/// Formats a `Set-Cookie` header value that immediately expires and clears the admin session cookie.
#[must_use]
pub fn build_clear_session_cookie(secure: bool) -> String {
    build_session_cookie("", 0, secure)
}

/// Extracts a best-effort client IP string from request headers or [`ConnectInfo`].
#[must_use]
pub fn extract_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    if let Some(first) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return first.to_owned();
    }
    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return real_ip.to_owned();
    }
    if let Some(addr) = peer {
        return addr.ip().to_string();
    }
    "unknown".to_owned()
}

fn extract_client_ip_from_request(request: &Request) -> String {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    extract_client_ip(request.headers(), peer)
}

/// Validates the `Origin` header (when present) against the target scheme and host for
/// cookie-authenticated write requests.
///
/// # Errors
/// Returns a human-readable rejection reason if `Origin` is malformed, `"null"`, or does not match
/// the request's target scheme and host.
pub fn validate_origin_for_write(headers: &HeaderMap, uri: &Uri) -> Result<(), String> {
    let Some(origin_header) = headers.get(ORIGIN) else {
        return Ok(());
    };
    let origin_raw = origin_header
        .to_str()
        .map_err(|_| "Origin header is not valid UTF-8".to_owned())?
        .trim();
    if origin_raw.is_empty() || origin_raw.eq_ignore_ascii_case("null") {
        return Err("Origin header must not be empty or null".to_owned());
    }

    let (origin_scheme, origin_authority) = parse_origin(origin_raw).ok_or_else(|| {
        format!("Origin header '{origin_raw}' is not a valid scheme://host origin")
    })?;

    let expected_scheme = if is_https_request(headers, uri) {
        "https"
    } else {
        "http"
    };

    let expected_host = headers
        .get(HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| uri.authority().map(axum::http::uri::Authority::as_str))
        .ok_or_else(|| "cannot verify Origin header because request Host is missing".to_owned())?;

    let norm_origin = normalize_host_port(&origin_scheme, &origin_authority);
    let norm_expected = normalize_host_port(expected_scheme, expected_host);

    if origin_scheme != expected_scheme || norm_origin != norm_expected {
        return Err(format!(
            "Origin '{origin_raw}' does not match target origin '{expected_scheme}://{expected_host}'"
        ));
    }

    Ok(())
}

fn parse_origin(raw: &str) -> Option<(String, String)> {
    let (scheme, rest) = raw.split_once("://")?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(scheme_lower.as_str(), "http" | "https") {
        return None;
    }
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('@')
    {
        return None;
    }
    Some((scheme_lower, rest.to_ascii_lowercase()))
}

fn normalize_host_port(scheme: &str, authority: &str) -> String {
    let lower = authority.trim().to_ascii_lowercase();
    let default_port = if scheme == "https" { ":443" } else { ":80" };
    if let Some(stripped) = lower.strip_suffix(default_port).filter(|s| !s.is_empty()) {
        return stripped.to_owned();
    }
    lower
}

fn is_state_changing_method(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn is_console_auth_exempt(method: &Method, path: &str) -> bool {
    if *method == Method::GET && path == HEALTHZ_PATH {
        return true;
    }
    if *method == Method::POST && path == AUTH_LOGIN_PATH {
        return true;
    }

    path.starts_with(AGENT_API_PREFIX) && !path.split('/').any(|segment| segment == "..")
}

fn unauthorized_response(allow_basic_auth: bool) -> Response {
    let msg = if allow_basic_auth {
        "valid session cookie or Basic credentials required"
    } else {
        "valid session cookie required"
    };
    let mut resp = ApiError::unauthorized(msg).into_response();
    let headers = resp.headers_mut();
    if allow_basic_auth {
        headers.insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static(BASIC_AUTH_CHALLENGE),
        );
    }
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn parse_basic_header(header_value: &str) -> Option<(String, String)> {
    let (scheme, encoded) = header_value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = STANDARD.decode(encoded.trim()).ok()?;
    let decoded_str = String::from_utf8(decoded).ok()?;
    let (user, pass) = decoded_str.split_once(':')?;
    Some((user.to_owned(), pass.to_owned()))
}

fn parse_bearer_header(header_value: &str) -> Option<&str> {
    let (scheme, token) = header_value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_basic_and_bearer_headers() {
        let basic = format!("Basic {}", STANDARD.encode("admin:s3cr3t:with:colon"));
        let parsed = parse_basic_header(&basic).expect("parse valid basic header");
        assert_eq!(parsed.0, "admin");
        assert_eq!(parsed.1, "s3cr3t:with:colon");

        assert_eq!(parse_bearer_header("Bearer tok-123"), Some("tok-123"));
        assert_eq!(parse_bearer_header("bearer tok-123"), Some("tok-123"));
        assert_eq!(parse_bearer_header("Bearer   "), None);
        assert_eq!(parse_bearer_header("Basic abc"), None);
    }

    #[test]
    fn console_auth_exemptions_cover_healthz_login_and_agent_api() {
        assert!(is_console_auth_exempt(&Method::GET, "/healthz"));
        assert!(!is_console_auth_exempt(&Method::POST, "/healthz"));
        assert!(!is_console_auth_exempt(&Method::HEAD, "/healthz"));
        assert!(!is_console_auth_exempt(&Method::GET, "/healthz/"));
        assert!(!is_console_auth_exempt(&Method::GET, "/healthz/live"));

        assert!(is_console_auth_exempt(&Method::POST, "/auth/login"));
        assert!(!is_console_auth_exempt(&Method::GET, "/auth/login"));
        assert!(!is_console_auth_exempt(&Method::GET, "/auth/session"));
        assert!(!is_console_auth_exempt(&Method::POST, "/auth/logout"));

        assert!(is_console_auth_exempt(
            &Method::POST,
            "/api/v1/agents/heartbeat"
        ));
        assert!(is_console_auth_exempt(
            &Method::POST,
            "/api/v1/agents/jobs/job-1/result"
        ));
        assert!(!is_console_auth_exempt(&Method::GET, "/api/v1/agents"));
        assert!(!is_console_auth_exempt(
            &Method::GET,
            "/api/v1/agents/../fleet"
        ));

        assert!(!is_console_auth_exempt(&Method::GET, "/"));
        assert!(!is_console_auth_exempt(&Method::GET, "/instances/123"));
        assert!(!is_console_auth_exempt(
            &Method::GET,
            "/_app/immutable/entry.js"
        ));
        assert!(!is_console_auth_exempt(&Method::GET, "/api/v1/fleet"));
        assert!(!is_console_auth_exempt(
            &Method::GET,
            "/api/v1/does-not-exist"
        ));
    }

    #[test]
    fn parses_session_cookie_and_formats_flags() {
        let mut headers = HeaderMap::new();
        headers.insert(
            COOKIE,
            HeaderValue::from_static("other=1; backplane_session=tok-abc-123; theme=dark"),
        );
        assert_eq!(
            parse_session_cookie(&headers).as_deref(),
            Some("tok-abc-123")
        );

        let http_cookie = build_session_cookie("tok-1", 43200, false);
        assert!(http_cookie.contains("backplane_session=tok-1"));
        assert!(http_cookie.contains("HttpOnly"));
        assert!(http_cookie.contains("SameSite=Strict"));
        assert!(http_cookie.contains("Path=/"));
        assert!(!http_cookie.contains("Secure"));

        let https_cookie = build_session_cookie("tok-1", 43200, true);
        assert!(https_cookie.contains("Secure"));
    }

    #[test]
    fn validates_origin_for_cookie_writes() {
        let uri: Uri = "/api/v1/instances".parse().expect("valid uri");

        // Absent Origin is permitted.
        let empty = HeaderMap::new();
        assert!(validate_origin_for_write(&empty, &uri).is_ok());

        // Matching http origin succeeds (including default port normalization).
        let mut ok_http = HeaderMap::new();
        ok_http.insert(HOST, HeaderValue::from_static("backplane.local"));
        ok_http.insert(
            ORIGIN,
            HeaderValue::from_static("http://backplane.local:80"),
        );
        assert!(validate_origin_for_write(&ok_http, &uri).is_ok());

        // Matching https via X-Forwarded-Proto succeeds.
        let mut ok_https = HeaderMap::new();
        ok_https.insert(HOST, HeaderValue::from_static("console.example.com"));
        ok_https.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        ok_https.insert(
            ORIGIN,
            HeaderValue::from_static("https://console.example.com"),
        );
        assert!(validate_origin_for_write(&ok_https, &uri).is_ok());

        // Mismatched host rejected.
        let mut bad_host = HeaderMap::new();
        bad_host.insert(HOST, HeaderValue::from_static("console.example.com"));
        bad_host.insert(ORIGIN, HeaderValue::from_static("http://evil.example.com"));
        assert!(validate_origin_for_write(&bad_host, &uri).is_err());

        // Scheme downgrade/mismatch rejected.
        let mut bad_scheme = HeaderMap::new();
        bad_scheme.insert(HOST, HeaderValue::from_static("console.example.com"));
        bad_scheme.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        bad_scheme.insert(
            ORIGIN,
            HeaderValue::from_static("http://console.example.com"),
        );
        assert!(validate_origin_for_write(&bad_scheme, &uri).is_err());

        // Null origin rejected.
        let mut null_origin = HeaderMap::new();
        null_origin.insert(HOST, HeaderValue::from_static("console.example.com"));
        null_origin.insert(ORIGIN, HeaderValue::from_static("null"));
        assert!(validate_origin_for_write(&null_origin, &uri).is_err());
    }

    #[test]
    fn login_rate_limiter_locks_out_after_threshold_and_clears_on_success() {
        let limiter = LoginRateLimiter::new(5, Duration::minutes(15));
        let t0 = Utc::now();

        for expected in 1..5 {
            let (count, locked) = limiter.record_failure("10.0.0.1", "alice", t0);
            assert_eq!(count, expected);
            assert!(locked.is_none());
            assert!(limiter.check_locked("10.0.0.1", "alice", t0).is_none());
        }

        // 5th failure activates lockout.
        let (count, locked) = limiter.record_failure("10.0.0.1", "alice", t0);
        assert_eq!(count, 5);
        assert_eq!(locked, Some(900));
        assert!(limiter.check_locked("10.0.0.1", "alice", t0).is_some());

        // Independent IP or username is unaffected.
        assert!(limiter.check_locked("10.0.0.2", "alice", t0).is_none());
        assert!(limiter.check_locked("10.0.0.1", "bob", t0).is_none());

        // After 15 minutes lockout expires.
        assert!(
            limiter
                .check_locked("10.0.0.1", "alice", t0 + Duration::minutes(16))
                .is_none()
        );

        // Success clears prior failures.
        let _ = limiter.record_failure("10.0.0.3", "alice", t0);
        let _ = limiter.record_failure("10.0.0.3", "alice", t0);
        limiter.record_success("10.0.0.3", "alice");
        let (after_clear, _) = limiter.record_failure("10.0.0.3", "alice", t0);
        assert_eq!(after_clear, 1);
    }

    #[test]
    fn agent_nonce_cache_enforces_min_ttl_rejects_replay_and_expires() {
        let cache = AgentNonceCache::new(Duration::seconds(30));
        assert_eq!(cache.ttl(), Duration::seconds(AGENT_NONCE_MIN_TTL_SECS));

        let node_a = Uuid::new_v4();
        let node_b = Uuid::new_v4();
        let t0 = Utc::now();

        assert!(cache.check_and_record(node_a, "nonce-1", t0));
        assert!(
            !cache.check_and_record(node_a, "nonce-1", t0 + Duration::seconds(60)),
            "replayed nonce within TTL must be rejected"
        );
        assert!(
            cache.check_and_record(node_b, "nonce-1", t0 + Duration::seconds(60)),
            "independent node can use distinct namespace"
        );
        assert!(
            cache.check_and_record(node_a, "nonce-1", t0 + Duration::seconds(121)),
            "expired nonce after TTL may be accepted again"
        );
    }
}
