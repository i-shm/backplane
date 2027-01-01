//! Pure-Rust safe cryptographic primitives for session hashing, CSRF binding, password hashing,
//! constant-time equality, and CSP inline-script digests.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use subtle::ConstantTimeEq;
use uuid::Uuid;

/// Default PBKDF2-HMAC-SHA256 iteration count for stored DB user passwords.
pub const DEFAULT_PBKDF2_ITERATIONS: u32 = 60_000;

/// Minimum accepted PBKDF2-HMAC-SHA256 iteration count during password verification.
const MIN_PBKDF2_ITERATIONS: u32 = 1_000;

/// Maximum accepted PBKDF2-HMAC-SHA256 iteration count to prevent verification DoS.
const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;

const CSRF_DOMAIN_PREFIX: &[u8] = b"backplane-csrf-v1:";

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

/// Constant-time byte slice comparison using [`subtle::ConstantTimeEq`].
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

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
    let digest = sha256(input);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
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
