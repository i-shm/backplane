//! Embedded SvelteKit static assets, extension-aware SPA fallback, and security headers.

use std::borrow::Cow;
use std::sync::LazyLock;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rust_embed::RustEmbed;

use crate::error::ApiError;

#[derive(RustEmbed)]
#[folder = "../../web/build"]
struct Assets;

const BASE_CSP_DIRECTIVES_SUFFIX: &str = "style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'";
const FALLBACK_CSP_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'";

#[rustfmt::skip]
const SHA256_INIT: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
    0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
];

#[rustfmt::skip]
const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5,
    0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3,
    0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc,
    0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13,
    0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3,
    0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5,
    0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208,
    0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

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

/// Middleware applying baseline security headers to all responses and `no-store` to `/api/*`.
pub async fn security_headers_middleware(request: Request, next: Next) -> Response {
    let is_api = is_api_path(request.uri().path());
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
    headers.insert(header::CONTENT_SECURITY_POLICY, CSP_HEADER.clone());

    if is_api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }

    response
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

/// Pure-Rust FIPS 180-4 SHA-256 digest used to compute CSP `'sha256-...'` hashes for
/// embedded inline scripts without adding extra crate dependencies.
fn sha256(input: &[u8]) -> [u8; 32] {
    let bit_len = u64::try_from(input.len()).unwrap_or(u64::MAX);
    let bit_len = bit_len.wrapping_mul(8);

    let mut padded = Vec::with_capacity(input.len() + 72);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut state = SHA256_INIT;

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (slot, b) in w[..16].iter_mut().zip(chunk.chunks_exact(4)) {
            *slot = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;

        for (&k, &word) in SHA256_K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut digest = [0u8; 32];
    for (slot, word) in digest.chunks_exact_mut(4).zip(state) {
        slot.copy_from_slice(&word.to_be_bytes());
    }
    digest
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
