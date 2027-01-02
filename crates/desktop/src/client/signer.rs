use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Sha256;

use crate::client::util::sha256_hex;

type HmacSha256 = Hmac<Sha256>;

/// HMAC-SHA256 request signer matching `crates/common/src/security/hmac.rs`.
///
/// Canonical string: `{timestamp}:{nonce}:{METHOD}:{path}:{sha256_hex(body)}`, where `path` is
/// the request target as sent: the path with its query string (API version 3).
/// Header value: `HMAC-SHA256 {timestamp}.{nonce}.{base64url_nopad(signature)}`.
pub struct Signer;

impl Signer {
    pub fn authorization(secret: &[u8], method: &str, path: &str, body: &[u8]) -> String {
        let (timestamp, nonce) = Self::timestamp_and_nonce();
        Self::authorization_with_params(secret, method, path, body, timestamp, &nonce)
    }

    /// The current Unix time and a fresh nonce for one signed request.
    pub fn timestamp_and_nonce() -> (u64, String) {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        (timestamp, uuid::Uuid::new_v4().simple().to_string())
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
        let body_hash = sha256_hex(body);
        format!("{timestamp}:{nonce}:{method}:{path}:{body_hash}")
    }

    /// The `path` to sign for `url`: its path and query string, exactly as they are sent.
    pub fn request_target(url: &reqwest::Url) -> String {
        match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        }
    }

    /// Decode a non-empty hexadecimal secret string; rejects malformed or odd-length input.
    pub fn decode_hex(hex_str: &str) -> Result<Vec<u8>, String> {
        let trimmed = hex_str.trim();
        if trimmed.is_empty() {
            return Err("API secret hex cannot be empty".to_owned());
        }
        hex::decode(trimmed).map_err(|err| format!("Invalid API secret hex: {err}"))
    }

    pub fn random_secret_hex() -> String {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        hex::encode(bytes)
    }
}
