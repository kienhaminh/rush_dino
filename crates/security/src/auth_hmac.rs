use std::{
    collections::{HashSet, VecDeque},
    sync::Mutex,
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use thiserror::Error;

type HmacSha256 = Hmac<Sha256>;

/// Maximum allowed clock skew between client and server (seconds).
pub const MAX_CLOCK_SKEW_SECS: u64 = 60;
/// How long nonces are retained in the replay-prevention cache.
const NONCE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_NONCES: usize = 16_384;
/// Precomputed SHA-256 hex digest of an empty byte slice.
const EMPTY_SHA256_HEX: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("missing Authorization header")]
    MissingHeader,
    #[error("malformed Authorization header")]
    MalformedHeader,
    #[error("timestamp out of allowed window")]
    TimestampExpired,
    #[error("nonce already seen (replay attack)")]
    ReplayedNonce,
    #[error("invalid HMAC signature")]
    InvalidSignature,
    #[error("nonce cache at capacity")]
    NonceCacheFull,
}

/// Parsed components from an `Authorization: HMAC-SHA256 <token>` header.
#[derive(Debug, Clone)]
pub struct HmacToken {
    pub timestamp: u64,
    pub nonce: String,
    pub signature: String,
}

/// Parse the HMAC token from an Authorization header value.
///
/// Expected format: `HMAC-SHA256 <timestamp_unix>.<nonce>.<signature_base64url>`
pub fn parse_hmac_header(header_value: &str) -> Result<HmacToken, AuthError> {
    let value = header_value.trim_start_matches("HMAC-SHA256 ");
    if value == header_value {
        return Err(AuthError::MalformedHeader);
    }

    let parts: Vec<&str> = value.splitn(3, '.').collect();
    if parts.len() != 3 {
        return Err(AuthError::MalformedHeader);
    }

    let timestamp: u64 = parts[0].parse().map_err(|_| AuthError::MalformedHeader)?;

    Ok(HmacToken {
        timestamp,
        nonce: parts[1].to_owned(),
        signature: parts[2].to_owned(),
    })
}

/// The `path` a client signs for `url`: its path and query string, exactly as they are sent.
pub fn request_target(url: &url::Url) -> String {
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    }
}

/// Build the canonical message that the client signs:
/// `"<timestamp>:<nonce>:<METHOD>:<path>:<sha256_body_hex>"`, where `path` is the request target
/// as sent: the path with its query string (API version 3; earlier versions left the query out).
pub fn canonical_message(
    timestamp: u64,
    nonce: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> String {
    if body.is_empty() {
        format!("{timestamp}:{nonce}:{method}:{path}:{EMPTY_SHA256_HEX}")
    } else {
        let body_hash = hex::encode(Sha256::digest(body));
        format!("{timestamp}:{nonce}:{method}:{path}:{body_hash}")
    }
}

fn compute_hmac_bytes(secret: &[u8], message: &str) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    mac.finalize().into_bytes().into()
}

/// Compute HMAC-SHA256 over a canonical message using the given secret key.
///
/// Returns the base64url-no-pad encoded signature.
pub fn compute_hmac(secret: &[u8], message: &str) -> String {
    URL_SAFE_NO_PAD.encode(compute_hmac_bytes(secret, message))
}

/// Bounded replay protection. Live nonces are never evicted to admit another request.
pub struct NonceCache {
    inner: Mutex<Nonces>,
}

#[derive(Default)]
struct Nonces {
    seen: HashSet<[u8; 32]>,
    expiry: VecDeque<(Instant, [u8; 32])>,
}

impl NonceCache {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Nonces::default()),
        }
    }

    /// Atomically remembers a verified request, refusing replays and saturation.
    pub(crate) fn check_and_insert(&self, nonce: &str) -> Result<(), AuthError> {
        let digest: [u8; 32] = Sha256::digest(nonce.as_bytes()).into();
        let mut cache = self.inner.lock().expect("nonce cache lock poisoned");
        let now = Instant::now();
        while cache
            .expiry
            .front()
            .is_some_and(|(expires, _)| *expires <= now)
        {
            let (_, expired) = cache.expiry.pop_front().expect("expiry front exists");
            cache.seen.remove(&expired);
        }
        if cache.seen.contains(&digest) {
            return Err(AuthError::ReplayedNonce);
        }
        if cache.seen.len() >= MAX_NONCES {
            return Err(AuthError::NonceCacheFull);
        }
        cache.seen.insert(digest);
        cache.expiry.push_back((now + NONCE_TTL, digest));
        Ok(())
    }
}

impl Default for NonceCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Full request-level auth verification.
///
/// Checks:
/// 1. Token parses correctly
/// 2. Timestamp is within ±`MAX_CLOCK_SKEW_SECS` of `now_unix`
/// 3. HMAC matches in constant time
/// 4. Nonce is fresh and can be retained until expiry
pub fn verify_request(
    header_value: &str,
    now_unix: u64,
    method: &str,
    path: &str,
    body: &[u8],
    secret: &[u8],
    nonce_cache: &NonceCache,
) -> Result<(), AuthError> {
    let token = parse_hmac_header(header_value)?;

    // Timestamp window check
    let diff = (now_unix as i64 - token.timestamp as i64).unsigned_abs();
    if diff > MAX_CLOCK_SKEW_SECS {
        return Err(AuthError::TimestampExpired);
    }

    // Signature check (constant-time compare on raw 32-byte MAC digest)
    let sig_bytes = URL_SAFE_NO_PAD
        .decode(&token.signature)
        .map_err(|_| AuthError::InvalidSignature)?;
    let expected_bytes = compute_hmac_bytes(
        secret,
        &canonical_message(token.timestamp, &token.nonce, method, path, body),
    );

    if !bool::from(sig_bytes.as_slice().ct_eq(&expected_bytes[..])) {
        return Err(AuthError::InvalidSignature);
    }
    nonce_cache.check_and_insert(&token.nonce)
}

#[cfg(test)]
#[path = "auth_hmac_tests.rs"]
mod tests;
