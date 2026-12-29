//! Constant-time HTTP Basic (console/admin) and Bearer (agent) authentication middleware.

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use subtle::ConstantTimeEq;

use crate::AppState;
use crate::error::ApiError;

/// Middleware enforcing HTTP Basic auth against `BACKPLANE_ADMIN_USER` / `BACKPLANE_ADMIN_PASSWORD`.
pub async fn require_admin_basic(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let authorized = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_basic_header)
        .is_some_and(|(user, pass)| {
            let user_ok = constant_time_eq(user.as_bytes(), state.auth.admin_user.as_bytes());
            let pass_ok = constant_time_eq(pass.as_bytes(), state.auth.admin_password.as_bytes());
            user_ok & pass_ok
        });

    if !authorized {
        let mut resp = ApiError::unauthorized("valid Basic credentials required").into_response();
        resp.headers_mut().insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"Backplane\""),
        );
        return resp;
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
            HeaderValue::from_static("Bearer realm=\"Backplane\""),
        );
        *resp.status_mut() = StatusCode::UNAUTHORIZED;
        return resp;
    }

    next.run(request).await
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
}
