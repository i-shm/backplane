//! Session cookie, legacy HTTP Basic, Bearer agent authentication, CSRF/Origin validation,
//! RBAC authorization, and in-memory login rate limiting.

use std::collections::HashMap;
use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, COOKIE, HOST, ORIGIN, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use backplane_domain::{AuditOutcome, AuthMethod, Permission, Role, SessionInfo};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, Duration, Utc};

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
const BASIC_AUTH_CHALLENGE: &str = "Basic realm=\"Backplane\"";
const BEARER_AUTH_CHALLENGE: &str = "Bearer realm=\"Backplane\"";
const AGENT_API_PREFIX: &str = "/api/v1/agents/";
const HEALTHZ_PATH: &str = "/healthz";
const AUTH_LOGIN_PATH: &str = "/auth/login";

/// Request extension storing the observed client IP address for downstream handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientIp(pub String);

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
        let mut guard = self.entries.lock().expect("login rate limiter lock poisoned");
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
        let mut guard = self.entries.lock().expect("login rate limiter lock poisoned");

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
        let mut guard = self.entries.lock().expect("login rate limiter lock poisoned");
        guard.remove(&key);
    }
}

fn rate_limit_key(ip: &str, username: &str) -> (String, String) {
    (
        ip.trim().to_owned(),
        username.trim().to_ascii_lowercase(),
    )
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
    request
        .extensions_mut()
        .insert(ClientIp(client_ip.clone()));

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
        let idle_expires_at = (session.last_seen_at + state.session_idle_ttl).min(session.expires_at);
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

/// Middleware enforcing HTTP Bearer auth against `BACKPLANE_AGENT_TOKEN`.
pub async fn require_agent_bearer(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let authorized = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_bearer_header)
        .is_some_and(|token| constant_time_eq(token.as_bytes(), state.auth.agent_token.as_bytes()));

    if !authorized {
        let mut resp = ApiError::unauthorized("valid Bearer agent token required").into_response();
        resp.headers_mut().insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static(BEARER_AUTH_CHALLENGE),
        );
        *resp.status_mut() = StatusCode::UNAUTHORIZED;
        return resp;
    }

    next.run(request).await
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
        ok_http.insert(ORIGIN, HeaderValue::from_static("http://backplane.local:80"));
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
}
