//! Integration tests for embedded SPA fallback routing, HEAD handling, and security headers.

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use backplane_control::config::AuthConfig;
use backplane_control::db::Store;
use backplane_control::{AppState, build_router};
use http_body_util::BodyExt;
use tempfile::TempDir;
use tower::ServiceExt;

async fn test_router() -> (TempDir, axum::Router) {
    let dir = tempfile::tempdir().expect("create temp dir");
    let db_path = dir.path().join("spa-test.db");
    let url = format!("sqlite://{}", db_path.display());
    let store = Store::connect(&url).await.expect("connect sqlite");
    let auth = AuthConfig {
        admin_user: "ops".to_owned(),
        admin_password: "secret".to_owned(),
        agent_token: "token".to_owned(),
    };
    let router = build_router(AppState::new(store, auth));
    (dir, router)
}

#[tokio::test]
async fn root_and_deep_link_serve_embedded_index_html_with_security_headers() {
    let (_dir, app) = test_router().await;

    for path in ["/", "/instances/123", "/system/components"] {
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

        assert_eq!(resp.status(), StatusCode::OK, "path={path}");
        let content_type = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            content_type.starts_with("text/html"),
            "expected text/html for {path}, got {content_type}"
        );
        assert_eq!(
            resp.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-cache")
        );
        assert_eq!(
            resp.headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            resp.headers()
                .get(header::X_FRAME_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert!(
            resp.headers().contains_key(header::CONTENT_SECURITY_POLICY),
            "expected Content-Security-Policy header for {path}"
        );

        let body = resp
            .into_body()
            .collect()
            .await
            .expect("read body")
            .to_bytes();
        let html = String::from_utf8(body.to_vec()).expect("valid utf8 html");
        assert!(html.contains("Backplane"), "body={html}");
    }
}

#[tokio::test]
async fn head_request_returns_headers_with_empty_body() {
    let (_dir, app) = test_router().await;

    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::HEAD)
                .uri("/instances/abc")
                .body(Body::empty())
                .expect("build HEAD request"),
        )
        .await
        .expect("call router");

    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().contains_key(header::CONTENT_LENGTH));
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect HEAD body")
        .to_bytes();
    assert!(body.is_empty(), "HEAD response body must be empty");
}

#[tokio::test]
async fn missing_asset_with_extension_returns_404_not_html() {
    let (_dir, app) = test_router().await;

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/_app/immutable/missing-bundle.js")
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
        !content_type.contains("text/html"),
        "missing JS asset must not serve HTML: {content_type}"
    );
}

fn is_sha256_csp_token(token: &str) -> bool {
    let Some(inner) = token
        .strip_prefix("'sha256-")
        .and_then(|s| s.strip_suffix('\''))
    else {
        return false;
    };
    inner.len() == 44
        && inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

#[tokio::test]
async fn csp_allows_embedded_sveltekit_inline_bootstrap_script() {
    let (_dir, app) = test_router().await;

    let resp = app
        .oneshot(
            Request::builder()
                .uri("/")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call router");

    assert_eq!(resp.status(), StatusCode::OK);
    let csp = resp
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .expect("response must include Content-Security-Policy")
        .to_owned();

    let directives: Vec<&str> = csp.split(';').map(str::trim).collect();
    assert!(directives.contains(&"default-src 'self'"), "{csp}");
    assert!(directives.contains(&"connect-src 'self'"), "{csp}");
    assert!(directives.contains(&"frame-ancestors 'none'"), "{csp}");
    assert!(directives.contains(&"base-uri 'self'"), "{csp}");

    let script_src = directives
        .iter()
        .copied()
        .find(|d| d.starts_with("script-src "))
        .expect("CSP must include script-src directive");
    let script_tokens: Vec<&str> = script_src.split_whitespace().collect();
    assert!(script_tokens.contains(&"'self'"), "{script_src}");

    let body = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let html = String::from_utf8(body.to_vec()).expect("valid utf8 html");

    if html.contains("<script>") || html.contains("__sveltekit_") {
        let has_sha256_hash = script_tokens.iter().copied().any(is_sha256_csp_token);
        assert!(
            has_sha256_hash,
            "CSP script-src missing 'sha256-...' hash for bootstrap script: {script_src}"
        );
        assert!(
            !script_tokens.contains(&"'unsafe-inline'"),
            "script-src should prefer sha256 hash over 'unsafe-inline': {script_src}"
        );
    }
}
