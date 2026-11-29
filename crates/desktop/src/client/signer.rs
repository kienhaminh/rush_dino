use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// HMAC-SHA256 request signer matching `crates/security/src/auth_hmac.rs` and `Signer.swift`.
///
/// Canonical string: `{timestamp}:{nonce}:{METHOD}:{path_without_query}:{sha256_hex(body)}`.
/// Header value: `HMAC-SHA256 {timestamp}.{nonce}.{base64url_nopad(signature)}`.
pub struct Signer;

impl Signer {
    pub fn authorization(secret: &[u8], method: &str, path: &str, body: &[u8]) -> String {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        Self::authorization_with_params(secret, method, path, body, timestamp, &nonce)
    }

    pub fn authorization_with_params(
        secret: &[u8],
        method: &str,
        path: &str,
        body: &[u8],
        timestamp: u64,
        nonce: &str,
    ) -> String {
        let canonical = Self::canonical_message(timestamp, nonce, method, path, body);
        let mut mac =
            HmacSha256::new_from_slice(secret).expect("HMAC-SHA256 accepts keys of any length");
        mac.update(canonical.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
    }

    pub fn canonical_message(
        timestamp: u64,
        nonce: &str,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> String {
        let path_without_query = path.split('?').next().unwrap_or(path);
        let body_hash = hex::encode(Sha256::digest(body));
        format!("{timestamp}:{nonce}:{method}:{path_without_query}:{body_hash}")
    }

    /// Decode a hex string; invalid byte pairs are skipped (matching `Signer.swift`).
    pub fn decode_hex(hex_str: &str) -> Vec<u8> {
        let bytes = hex_str.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        let mut idx = 0;
        while idx + 1 < bytes.len() {
            if let Ok(pair) = std::str::from_utf8(&bytes[idx..idx + 2])
                && let Ok(val) = u8::from_str_radix(pair, 16)
            {
                out.push(val);
            }
            idx += 2;
        }
        out
    }

    pub fn random_secret_hex() -> String {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        hex::encode(bytes)
    }
}
