//! Embedded SvelteKit static assets, extension-aware SPA fallback, and security headers.

use std::borrow::Cow;
use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::Request;
use axum::http::header::HeaderName;
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rust_embed::RustEmbed;

use crate::auth::is_https_request;
use crate::crypto::sha256;
use crate::error::ApiError;

#[derive(RustEmbed)]
#[folder = "../../web/build"]
struct Assets;

const BASE_CSP_DIRECTIVES_SUFFIX: &str = "style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'";
const FALLBACK_CSP_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'";
const PERMISSIONS_POLICY_VALUE: &str = "accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()";
const HSTS_HEADER_VALUE: &str = "max-age=31536000; includeSubDomains";

static CSP_HEADER: LazyLock<HeaderValue> = LazyLock::new(|| {
    let index_asset = Assets::get("index.html");
    let index_html = index_asset
        .as_ref()
        .and_then(|asset| std::str::from_utf8(asset.data.as_ref()).ok());
    let policy = build_csp_policy(index_html);
    match HeaderValue::from_str(&policy) {
        Ok(value) => value,
        Err(_) => HeaderValue::from_static(FALLBACK_CSP_POLICY),
    }
});

/// Middleware applying security headers to all responses, `Cache-Control: no-store` to `/api/*`
/// and `/auth/*`, `Permissions-Policy`, CSP with `frame-ancestors 'none'` (merged safely without
/// breaking the embedded SPA), and HSTS when served over HTTPS or `X-Forwarded-Proto: https`.
pub async fn security_headers_middleware(request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let no_store = is_api_path(path) || is_auth_path(path);
    let is_https = is_https_request(request.headers(), request.uri());
    let mut response = next.run(request).await;
    let headers = response.headers_mut();

    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(PERMISSIONS_POLICY_VALUE),
    );

    merge_csp_frame_ancestors(headers);

    if is_https {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static(HSTS_HEADER_VALUE),
        );
    }

    if no_store {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }

    response
}

fn merge_csp_frame_ancestors(headers: &mut axum::http::HeaderMap) {
    let Some(existing) = headers
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
    else {
        headers.insert(header::CONTENT_SECURITY_POLICY, CSP_HEADER.clone());
        return;
    };

    let has_frame_ancestors = existing.split(';').map(str::trim).any(|directive| {
        directive
            .to_ascii_lowercase()
            .starts_with("frame-ancestors")
    });
    if has_frame_ancestors {
        return;
    }

    let trimmed = existing.trim().trim_end_matches(';');
    let merged = if trimmed.is_empty() {
        FALLBACK_CSP_POLICY.to_owned()
    } else {
        format!("{trimmed}; frame-ancestors 'none'")
    };
    if let Ok(value) = HeaderValue::from_str(&merged) {
        headers.insert(header::CONTENT_SECURITY_POLICY, value);
    }
}

/// Fallback handler mounted after all API routes.
///
/// - Unknown `/api` or `/api/*` routes return JSON `404 Not Found` (never SPA HTML).
/// - Existing embedded files are served with inferred MIME type and cache policy.
/// - Missing paths with a file extension return `404 Not Found` (not `index.html`).
/// - Extensionless non-API paths fall back to `index.html` for client-side SPA routing.
pub async fn fallback_handler(method: Method, uri: Uri) -> Response {
    let raw_path = uri.path();

    if is_api_path(raw_path) {
        return ApiError::not_found(format!("API route not found: {raw_path}")).into_response();
    }

    if method != Method::GET && method != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }

    let is_head = method == Method::HEAD;
    let trimmed = raw_path.trim_start_matches('/');

    if trimmed.is_empty() {
        return serve_index(is_head);
    }

    if let Some(asset) = Assets::get(trimmed) {
        let cache = cache_control_for_asset(trimmed);
        return build_asset_response(trimmed, asset.data.as_ref(), cache, is_head);
    }

    if has_file_extension(trimmed) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }

    serve_index(is_head)
}

fn serve_index(is_head: bool) -> Response {
    match Assets::get("index.html") {
        Some(asset) => build_asset_response("index.html", asset.data.as_ref(), "no-cache", is_head),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "embedded web UI index.html is unavailable",
        )
            .into_response(),
    }
}

fn build_asset_response(
    path: &str,
    bytes: &[u8],
    cache_control: &'static str,
    is_head: bool,
) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let content_type = if mime.type_() == "text" && mime.subtype() == "html" {
        "text/html; charset=utf-8".to_owned()
    } else {
        mime.essence_str().to_owned()
    };

    let body = if is_head {
        Body::empty()
    } else {
        Body::from(bytes.to_vec())
    };

    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();

    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    if let Ok(len_value) = HeaderValue::from_str(&bytes.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, len_value);
    }

    response
}

fn cache_control_for_asset(path: &str) -> &'static str {
    if path.starts_with("_app/immutable/") {
        "public, max-age=31536000, immutable"
    } else if path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=300"
    }
}

fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

fn is_auth_path(path: &str) -> bool {
    path == "/auth" || path.starts_with("/auth/")
}

fn has_file_extension(trimmed_path: &str) -> bool {
    let last_segment = trimmed_path.rsplit('/').next().unwrap_or("");
    matches!(last_segment.rfind('.'), Some(idx) if idx > 0 && idx + 1 < last_segment.len())
}

/// Builds the Content-Security-Policy header value, appending a `'sha256-...'` source to
/// `script-src` for each distinct inline `<script>` block in the embedded `index.html`.
fn build_csp_policy(index_html: Option<&str>) -> String {
    let mut script_src = String::from("script-src 'self'");
    if let Some(html) = index_html {
        let normalized = normalize_html_newlines(html);
        let mut seen = Vec::new();
        for script in extract_inline_scripts(&normalized) {
            let digest = sha256(script.as_bytes());
            let hash = STANDARD.encode(digest);
            if !seen.contains(&hash) {
                script_src.push_str(" 'sha256-");
                script_src.push_str(&hash);
                script_src.push('\'');
                seen.push(hash);
            }
        }
    }
    format!("default-src 'self'; {script_src}; {BASE_CSP_DIRECTIVES_SUFFIX}")
}

/// Normalizes `\r\n` and standalone `\r` to `\n` per the HTML5 input stream preprocessing rules.
fn normalize_html_newlines(html: &str) -> Cow<'_, str> {
    if !html.contains('\r') {
        return Cow::Borrowed(html);
    }
    Cow::Owned(html.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Extracts the exact inner text of every non-empty inline `<script>` element (no `src` attribute).
fn extract_inline_scripts(html: &str) -> Vec<&str> {
    let bytes = html.as_bytes();
    let mut scripts = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let Some(rel_lt) = bytes[i..].iter().position(|&b| b == b'<') else {
            break;
        };
        let tag_start = i + rel_lt;

        if bytes[tag_start..].starts_with(b"<!--") {
            let comment_body = tag_start + 4;
            if let Some(rel_end) = find_bytes(&bytes[comment_body..], b"-->") {
                i = comment_body + rel_end + 3;
                continue;
            }
            break;
        }

        if !starts_with_ascii_tag(&bytes[tag_start..], b"<script") {
            i = tag_start + 1;
            continue;
        }

        let after_name = tag_start + b"<script".len();
        let Some(tag_end) = find_tag_end(bytes, after_name) else {
            break;
        };

        let attrs = &bytes[after_name..tag_end];
        let self_closing = attrs
            .iter()
            .rev()
            .find(|b| !b.is_ascii_whitespace())
            .is_some_and(|&b| b == b'/');
        if self_closing {
            i = tag_end + 1;
            continue;
        }

        let content_start = tag_end + 1;
        let Some(close_start) = find_script_close_tag(bytes, content_start) else {
            break;
        };

        if !has_src_attribute(attrs) && content_start < close_start {
            scripts.push(&html[content_start..close_start]);
        }

        let after_close_name = close_start + b"</script".len();
        let Some(close_end) = find_tag_end(bytes, after_close_name) else {
            break;
        };
        i = close_end + 1;
    }

    scripts
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn starts_with_ascii_tag(slice: &[u8], prefix: &[u8]) -> bool {
    if slice.len() < prefix.len() || !slice[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return false;
    }
    slice
        .get(prefix.len())
        .is_some_and(|&next| next.is_ascii_whitespace() || next == b'>' || next == b'/')
}

fn find_tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (offset, &b) in bytes[start..].iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(start + offset),
            None => {}
        }
    }
    None
}

fn find_script_close_tag(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    while i < bytes.len() {
        let rel_lt = bytes[i..].iter().position(|&b| b == b'<')?;
        let pos = i + rel_lt;
        if starts_with_ascii_tag(&bytes[pos..], b"</script") {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

fn has_src_attribute(attrs: &[u8]) -> bool {
    let mut i = 0;
    while i < attrs.len() {
        while i < attrs.len() && (attrs[i].is_ascii_whitespace() || attrs[i] == b'/') {
            i += 1;
        }
        if i >= attrs.len() {
            break;
        }

        let name_start = i;
        while i < attrs.len()
            && !attrs[i].is_ascii_whitespace()
            && attrs[i] != b'='
            && attrs[i] != b'/'
        {
            i += 1;
        }
        if attrs[name_start..i].eq_ignore_ascii_case(b"src") {
            return true;
        }

        while i < attrs.len() && attrs[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < attrs.len() && attrs[i] == b'=' {
            i += 1;
            while i < attrs.len() && attrs[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < attrs.len() && (attrs[i] == b'"' || attrs[i] == b'\'') {
                let quote = attrs[i];
                i += 1;
                while i < attrs.len() && attrs[i] != quote {
                    i += 1;
                }
                if i < attrs.len() {
                    i += 1;
                }
            } else {
                while i < attrs.len() && !attrs[i].is_ascii_whitespace() && attrs[i] != b'/' {
                    i += 1;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_api_and_file_extensions() {
        assert!(is_api_path("/api"));
        assert!(is_api_path("/api/v1/fleet"));
        assert!(!is_api_path("/api-docs"));
        assert!(!is_api_path("/instances/123"));

        assert!(has_file_extension("app.js"));
        assert!(has_file_extension("_app/immutable/chunk.abc123.js"));
        assert!(has_file_extension("favicon.ico"));
        assert!(!has_file_extension("instances/123"));
        assert!(!has_file_extension("system/components"));
        assert!(!has_file_extension(""));
    }

    #[test]
    fn selects_cache_control_policies() {
        assert_eq!(
            cache_control_for_asset("_app/immutable/entry/start.js"),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(cache_control_for_asset("index.html"), "no-cache");
        assert_eq!(
            cache_control_for_asset("favicon.png"),
            "public, max-age=300"
        );
    }

    #[test]
    fn sha256_matches_nist_test_vectors() {
        #[rustfmt::skip]
        let empty_expected: [u8; 32] = [
            0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14,
            0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
            0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c,
            0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
        ];
        assert_eq!(sha256(b""), empty_expected);
        assert_eq!(
            STANDARD.encode(sha256(b"")),
            "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
        );

        #[rustfmt::skip]
        let abc_expected: [u8; 32] = [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea,
            0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
            0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c,
            0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
        ];
        assert_eq!(sha256(b"abc"), abc_expected);
        assert_eq!(
            STANDARD.encode(sha256(b"abc")),
            "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
        );

        #[rustfmt::skip]
        let two_block_expected: [u8; 32] = [
            0x24, 0x8d, 0x6a, 0x61, 0xd2, 0x06, 0x38, 0xb8,
            0xe5, 0xc0, 0x26, 0x93, 0x0c, 0x3e, 0x60, 0x39,
            0xa3, 0x3c, 0xe4, 0x59, 0x64, 0xff, 0x21, 0x67,
            0xf6, 0xec, 0xed, 0xd4, 0x19, 0xdb, 0x06, 0xc1,
        ];
        let two_block_input = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(sha256(two_block_input), two_block_expected);
    }

    #[test]
    fn build_csp_policy_hashes_inline_scripts_and_ignores_external_or_commented() {
        assert_eq!(build_csp_policy(None), FALLBACK_CSP_POLICY);
        assert_eq!(
            build_csp_policy(Some("<html><body><h1>Backplane</h1></body></html>")),
            FALLBACK_CSP_POLICY
        );

        let html = concat!(
            "<!doctype html><html><body>",
            "<!-- <script>commentedOut()</script> -->",
            "<script src=\"/_app/immutable/entry/start.js\">ignoredExternal()</script>",
            "<script data-src=\"ignored\">abc</script>",
            "<script>abc</script>",
            "</body></html>"
        );
        let policy = build_csp_policy(Some(html));
        let expected_script_src =
            "script-src 'self' 'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=';";
        assert!(policy.contains(expected_script_src), "{policy}");
        assert!(policy.contains("default-src 'self'"), "{policy}");
        assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
        assert!(policy.contains("base-uri 'self'"), "{policy}");

        let data_src_only = build_csp_policy(Some("<script data-src=\"ignored\">abc</script>"));
        assert!(
            data_src_only.contains(expected_script_src),
            "{data_src_only}"
        );

        let crlf_policy = build_csp_policy(Some("<script>\r\nabc\r\n</script>"));
        let lf_policy = build_csp_policy(Some("<script>\nabc\n</script>"));
        assert_eq!(crlf_policy, lf_policy);
        assert!(crlf_policy.contains("'sha256-"), "{crlf_policy}");
    }

    #[test]
    fn csp_header_authorizes_embedded_index_inline_scripts() {
        let Some(asset) = Assets::get("index.html") else {
            return;
        };
        let html = std::str::from_utf8(asset.data.as_ref()).expect("embedded index.html is utf8");
        let normalized = normalize_html_newlines(html);
        let inline_scripts = extract_inline_scripts(&normalized);

        let csp = CSP_HEADER.to_str().expect("CSP header is valid ASCII");
        let script_src = csp
            .split(';')
            .map(str::trim)
            .find(|directive| directive.starts_with("script-src "))
            .expect("CSP includes script-src directive");
        let tokens: Vec<&str> = script_src.split_whitespace().collect();

        assert!(tokens.contains(&"'self'"), "script-src={script_src}");
        if html.contains("__sveltekit_") {
            assert!(
                !inline_scripts.is_empty(),
                "SvelteKit index.html must yield its inline bootstrap script"
            );
        }

        for script in inline_scripts {
            let expected = format!("'sha256-{}'", STANDARD.encode(sha256(script.as_bytes())));
            assert!(
                tokens.contains(&expected.as_str()),
                "CSP script-src missing hash {expected} for embedded inline script: {script_src}"
            );
        }
    }
}
