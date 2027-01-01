//! Shared per-node agent HMAC-SHA256 request signing primitives and protocol constants.
//!
//! Both `backplane-agent` (request signer) and `backplane-control` (request verifier) share this
//! module so canonical signing strings, header names, and SHA-256/HMAC-SHA256 computations are
//! guaranteed to match byte-for-byte without duplicating cryptographic code or introducing
//! `unsafe` blocks.

use std::fmt::Write as _;

/// HTTP header carrying the authenticating node UUID for per-node agent requests.
pub const AGENT_HEADER_NODE: &str = "x-backplane-node";

/// HTTP header carrying the request timestamp as Unix epoch seconds (UTC).
pub const AGENT_HEADER_TIMESTAMP: &str = "x-backplane-timestamp";

/// HTTP header carrying a per-request unique random nonce for replay protection.
pub const AGENT_HEADER_NONCE: &str = "x-backplane-nonce";

/// HTTP header carrying the lowercase hex HMAC-SHA256 request signature.
pub const AGENT_HEADER_SIGNATURE: &str = "x-backplane-signature";

/// Maximum permitted clock skew in seconds between `X-Backplane-Timestamp` and server time (±60s).
pub const AGENT_TIMESTAMP_SKEW_SECS: u64 = 60;

/// Minimum replay-cache retention window in seconds for observed agent nonces (120s).
pub const AGENT_NONCE_MIN_TTL_SECS: i64 = 120;

/// Default replay-cache retention window in seconds for observed agent nonces (180s >= 120s).
pub const AGENT_NONCE_DEFAULT_TTL_SECS: i64 = 180;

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

/// Pure-Rust FIPS 180-4 SHA-256 digest.
#[must_use]
pub fn sha256(input: &[u8]) -> [u8; 32] {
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

/// Computes lowercase hexadecimal SHA-256 digest of `input`.
#[must_use]
pub fn sha256_hex(input: &[u8]) -> String {
    encode_hex_lower(&sha256(input))
}

/// Computes RFC 2104 HMAC-SHA256 over `message` keyed by `key`.
#[must_use]
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0u8; 64];
    let mut opad = [0u8; 64];
    for i in 0..64 {
        ipad[i] = key_block[i] ^ 0x36;
        opad[i] = key_block[i] ^ 0x5c;
    }

    let mut inner_input = Vec::with_capacity(64 + message.len());
    inner_input.extend_from_slice(&ipad);
    inner_input.extend_from_slice(message);
    let inner_digest = sha256(&inner_input);

    let mut outer_input = [0u8; 96];
    outer_input[..64].copy_from_slice(&opad);
    outer_input[64..].copy_from_slice(&inner_digest);
    sha256(&outer_input)
}

/// Computes lowercase hexadecimal RFC 2104 HMAC-SHA256 over `message` keyed by `key`.
#[must_use]
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    encode_hex_lower(&hmac_sha256(key, message))
}

/// Derives the lowercase hex SHA-256 credential hash stored in `agent_node_credentials.secret_hash`
/// and used as the symmetric HMAC-SHA256 signing key.
///
/// Storing only `sha256_hex(raw_token)` ensures the plaintext token returned once at issuance or
/// rotation is never persisted in SQLite.
#[must_use]
pub fn derive_agent_secret_hash(raw_secret: &str) -> String {
    sha256_hex(raw_secret.as_bytes())
}

/// Builds the canonical signing string for `/api/v1/agents/*` HMAC authentication:
///
/// `METHOD\nPATH_AND_QUERY\nTIMESTAMP\nNONCE\nSHA256_HEX(BODY)`
#[must_use]
pub fn agent_canonical_string(
    method: &str,
    path_and_query: &str,
    timestamp: &str,
    nonce: &str,
    body_sha256_hex: &str,
) -> String {
    let method_upper = method.to_ascii_uppercase();
    format!("{method_upper}\n{path_and_query}\n{timestamp}\n{nonce}\n{body_sha256_hex}")
}

/// Computes the `X-Backplane-Signature` lowercase hex HMAC-SHA256 directly from a stored
/// `secret_hash` (`sha256_hex(raw_secret)`).
#[must_use]
pub fn sign_agent_request_with_secret_hash(
    secret_hash: &str,
    method: &str,
    path_and_query: &str,
    timestamp: &str,
    nonce: &str,
    body: &[u8],
) -> String {
    let body_hash = sha256_hex(body);
    let canonical = agent_canonical_string(method, path_and_query, timestamp, nonce, &body_hash);
    hmac_sha256_hex(secret_hash.as_bytes(), canonical.as_bytes())
}

/// Computes the `X-Backplane-Signature` lowercase hex HMAC-SHA256 from the plaintext per-node
/// `raw_secret` held by `backplane-agent`.
#[must_use]
pub fn sign_agent_request(
    raw_secret: &str,
    method: &str,
    path_and_query: &str,
    timestamp: &str,
    nonce: &str,
    body: &[u8],
) -> String {
    let secret_hash = derive_agent_secret_hash(raw_secret);
    sign_agent_request_with_secret_hash(
        &secret_hash,
        method,
        path_and_query,
        timestamp,
        nonce,
        body,
    )
}

fn encode_hex_lower(bytes: &[u8; 32]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_match_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let key = [0x0bu8; 20];
        assert_eq!(
            hmac_sha256_hex(&key, b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn agent_request_signature_matches_between_raw_secret_and_stored_hash() {
        let raw_secret = "bpa_example_per_node_secret_token";
        let secret_hash = derive_agent_secret_hash(raw_secret);
        let body = br#"{"node_id":"00000000-0000-0000-0000-000000000000"}"#;

        let from_raw = sign_agent_request(
            raw_secret,
            "post",
            "/api/v1/agents/heartbeat?v=1",
            "1767225600",
            "nonce-abc-123",
            body,
        );
        let from_hash = sign_agent_request_with_secret_hash(
            &secret_hash,
            "POST",
            "/api/v1/agents/heartbeat?v=1",
            "1767225600",
            "nonce-abc-123",
            body,
        );

        assert_eq!(from_raw, from_hash);
        assert_eq!(from_raw.len(), 64);

        let altered_body = sign_agent_request(
            raw_secret,
            "POST",
            "/api/v1/agents/heartbeat?v=1",
            "1767225600",
            "nonce-abc-123",
            b"{}",
        );
        assert_ne!(from_raw, altered_body);
    }
}
