//! Pure-Rust safe cryptographic primitives for session hashing, CSRF binding, password hashing,
//! per-node agent credential token generation, constant-time equality, and CSP inline-script digests.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use subtle::ConstantTimeEq;
use uuid::Uuid;

pub use backplane_domain::{hmac_sha256, hmac_sha256_hex, sha256, sha256_hex};

/// Default PBKDF2-HMAC-SHA256 iteration count for stored DB user passwords.
pub const DEFAULT_PBKDF2_ITERATIONS: u32 = 60_000;

/// Minimum accepted PBKDF2-HMAC-SHA256 iteration count during password verification.
const MIN_PBKDF2_ITERATIONS: u32 = 1_000;

/// Maximum accepted PBKDF2-HMAC-SHA256 iteration count to prevent verification DoS.
const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;

const CSRF_DOMAIN_PREFIX: &[u8] = b"backplane-csrf-v1:";

/// Constant-time byte slice comparison using [`subtle::ConstantTimeEq`].
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

/// Derives a 32-byte key using RFC 2898 PBKDF2-HMAC-SHA256.
#[must_use]
pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut salt_and_index = Vec::with_capacity(salt.len() + 4);
    salt_and_index.extend_from_slice(salt);
    salt_and_index.extend_from_slice(&1u32.to_be_bytes());

    let mut u = hmac_sha256(password, &salt_and_index);
    let mut dk = u;

    for _ in 1..iterations.max(1) {
        u = hmac_sha256(password, &u);
        for (dst, src) in dk.iter_mut().zip(u.iter()) {
            *dst ^= *src;
        }
    }

    dk
}

/// Generates `N` uniform OS-CSPRNG bytes using v4 UUID entropy while skipping fixed version and
/// variant bytes.
#[must_use]
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    let mut idx = 0usize;
    while idx < N {
        let bytes = Uuid::new_v4().into_bytes();
        for (pos, &byte) in bytes.iter().enumerate() {
            if pos == 6 || pos == 8 {
                continue;
            }
            if idx < N {
                out[idx] = byte;
                idx += 1;
            }
        }
    }
    out
}

/// Generates a URL-safe base64-encoded 256-bit random session token.
#[must_use]
pub fn generate_session_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// Generates a URL-safe random 256-bit per-node agent credential secret (`bpa_<token>`).
#[must_use]
pub fn generate_agent_secret_token() -> String {
    format!("bpa_{}", generate_session_token())
}

/// Derives a session-bound CSRF token from the raw session cookie token via domain-separated
/// SHA-256.
///
/// Because only `sha256_hex(raw_token)` is stored in SQLite, a read-only database compromise
/// cannot recover either the raw session token or its derived CSRF token.
#[must_use]
pub fn derive_csrf_token(raw_session_token: &str) -> String {
    let mut input = Vec::with_capacity(CSRF_DOMAIN_PREFIX.len() + raw_session_token.len());
    input.extend_from_slice(CSRF_DOMAIN_PREFIX);
    input.extend_from_slice(raw_session_token.as_bytes());
    URL_SAFE_NO_PAD.encode(sha256(&input))
}

/// Hashes a password with a fresh 16-byte salt using PBKDF2-HMAC-SHA256 at
/// [`DEFAULT_PBKDF2_ITERATIONS`].
#[must_use]
pub fn hash_password(password: &str) -> String {
    hash_password_with_iterations(password, DEFAULT_PBKDF2_ITERATIONS)
}

/// Hashes a password with a fresh 16-byte salt using PBKDF2-HMAC-SHA256 at an explicit iteration
/// count (clamped to `[MIN_PBKDF2_ITERATIONS, MAX_PBKDF2_ITERATIONS]`).
#[must_use]
pub fn hash_password_with_iterations(password: &str, iterations: u32) -> String {
    let iters = iterations.clamp(MIN_PBKDF2_ITERATIONS, MAX_PBKDF2_ITERATIONS);
    let salt = random_bytes::<16>();
    let dk = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iters);
    format!(
        "pbkdf2-sha256${iters}${}${}",
        URL_SAFE_NO_PAD.encode(salt),
        URL_SAFE_NO_PAD.encode(dk)
    )
}

/// Verifies `password` against an encoded PBKDF2-HMAC-SHA256 hash string in constant time.
#[must_use]
pub fn verify_password(password: &str, encoded_hash: &str) -> bool {
    let mut parts = encoded_hash.split('$');
    let Some(algo) = parts.next() else {
        return false;
    };
    let Some(iters_raw) = parts.next() else {
        return false;
    };
    let Some(salt_b64) = parts.next() else {
        return false;
    };
    let Some(dk_b64) = parts.next() else {
        return false;
    };
    if parts.next().is_some() || algo != "pbkdf2-sha256" {
        return false;
    }

    let Ok(iters) = iters_raw.parse::<u32>() else {
        return false;
    };
    if !(MIN_PBKDF2_ITERATIONS..=MAX_PBKDF2_ITERATIONS).contains(&iters) {
        return false;
    }

    let Ok(salt) = URL_SAFE_NO_PAD.decode(salt_b64) else {
        return false;
    };
    if salt.len() < 8 {
        return false;
    }

    let Ok(expected_dk) = URL_SAFE_NO_PAD.decode(dk_b64) else {
        return false;
    };
    if expected_dk.len() != 32 {
        return false;
    }

    let actual_dk = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iters);
    constant_time_eq(&actual_dk, &expected_dk)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    #[test]
    fn sha256_and_hex_match_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_case_1() {
        let key = [0x0bu8; 20];
        let mac = hmac_sha256(&key, b"Hi There");
        let mut hex = String::with_capacity(64);
        for b in mac {
            let _ = write!(&mut hex, "{b:02x}");
        }
        assert_eq!(
            hex,
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn pbkdf2_hmac_sha256_matches_standard_vectors() {
        let dk1 = pbkdf2_hmac_sha256(b"password", b"salt", 1);
        let mut hex1 = String::with_capacity(64);
        for b in dk1 {
            let _ = write!(&mut hex1, "{b:02x}");
        }
        assert_eq!(
            hex1,
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );

        let dk2 = pbkdf2_hmac_sha256(b"password", b"salt", 2);
        let mut hex2 = String::with_capacity(64);
        for b in dk2 {
            let _ = write!(&mut hex2, "{b:02x}");
        }
        assert_eq!(
            hex2,
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
    }

    #[test]
    fn password_hash_and_verify_roundtrip() {
        let encoded = hash_password_with_iterations("correct-horse-battery", 2_000);
        assert!(encoded.starts_with("pbkdf2-sha256$2000$"));
        assert!(!encoded.contains("correct-horse-battery"));
        assert!(verify_password("correct-horse-battery", &encoded));
        assert!(!verify_password("wrong-password", &encoded));
        assert!(!verify_password("correct-horse-battery", "malformed"));
    }

    #[test]
    fn session_token_and_csrf_derivation_are_distinct_and_deterministic() {
        let tok1 = generate_session_token();
        let tok2 = generate_session_token();
        assert_ne!(tok1, tok2);
        assert!(tok1.len() >= 43);

        let csrf1a = derive_csrf_token(&tok1);
        let csrf1b = derive_csrf_token(&tok1);
        let csrf2 = derive_csrf_token(&tok2);
        assert_eq!(csrf1a, csrf1b);
        assert_ne!(csrf1a, csrf2);
        assert_ne!(csrf1a, tok1);
        assert_ne!(csrf1a, sha256_hex(tok1.as_bytes()));
    }
}
