//! Constant-time HTTP Basic (console/admin) and Bearer (agent) authentication middleware.

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use subtle::ConstantTimeEq;

use crate::AppState;
use crate::error::ApiError;

const BASIC_AUTH_CHALLENGE: &str = "Basic realm=\"Backplane\"";
const BEARER_AUTH_CHALLENGE: &str = "Bearer realm=\"Backplane\"";
const AGENT_API_PREFIX: &str = "/api/v1/agents/";
const HEALTHZ_PATH: &str = "/healthz";

/// Middleware enforcing HTTP Basic auth across the web console, static assets, and non-exempt API
/// routes.
///
/// Only `GET /healthz` (exact path) and paths under `/api/v1/agents/` (which enforce Bearer auth
/// separately) are exempted. Every other request—including `/`, SPA deep links, static assets such
/// as `/_app/...`, admin API routes, and unknown non-agent `/api/*` paths—must provide valid
/// `BACKPLANE_ADMIN_USER` / `BACKPLANE_ADMIN_PASSWORD` credentials; otherwise a `401 Unauthorized`
/// response with `WWW-Authenticate: Basic realm="Backplane"` is returned so browsers prompt for
/// credentials.
pub async fn require_console_basic(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if is_console_auth_exempt(request.method(), request.uri().path()) {
        return next.run(request).await;
    }

    if !has_valid_admin_basic(&request, &state) {
        return unauthorized_basic_response();
    }

    next.run(request).await
}

/// Middleware enforcing HTTP Basic auth against `BACKPLANE_ADMIN_USER` / `BACKPLANE_ADMIN_PASSWORD`.
pub async fn require_admin_basic(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if !has_valid_admin_basic(&request, &state) {
        return unauthorized_basic_response();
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

fn is_console_auth_exempt(method: &Method, path: &str) -> bool {
    if *method == Method::GET && path == HEALTHZ_PATH {
        return true;
    }

    path.starts_with(AGENT_API_PREFIX) && !path.split('/').any(|segment| segment == "..")
}

fn has_valid_admin_basic(request: &Request, state: &AppState) -> bool {
    request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_basic_header)
        .is_some_and(|(user, pass)| {
            let user_ok = constant_time_eq(user.as_bytes(), state.auth.admin_user.as_bytes());
            let pass_ok = constant_time_eq(pass.as_bytes(), state.auth.admin_password.as_bytes());
            user_ok & pass_ok
        })
}

fn unauthorized_basic_response() -> Response {
    let mut resp = ApiError::unauthorized("valid Basic credentials required").into_response();
    let headers = resp.headers_mut();
    headers.insert(
        WWW_AUTHENTICATE,
        HeaderValue::from_static(BASIC_AUTH_CHALLENGE),
    );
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

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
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
    fn constant_time_eq_compares_bytes() {
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"short"));
    }

    #[test]
    fn console_auth_exemptions_cover_only_get_healthz_and_agent_api() {
        assert!(is_console_auth_exempt(&Method::GET, "/healthz"));
        assert!(!is_console_auth_exempt(&Method::POST, "/healthz"));
        assert!(!is_console_auth_exempt(&Method::HEAD, "/healthz"));
        assert!(!is_console_auth_exempt(&Method::GET, "/healthz/"));
        assert!(!is_console_auth_exempt(&Method::GET, "/healthz/live"));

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
}
