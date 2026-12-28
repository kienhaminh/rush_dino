//! Requests signed by a desktop's own Ed25519 device key, and one-time connect codes.
//!
//! A desktop stores its private key locally; the server stores only the public key
//! (`operator_devices`). Each request is signed over the same canonical message as the operator
//! HMAC (`auth_hmac::canonical_message`), prefixed with a scheme tag and the device id, so a leaked
//! `data.db` or `credentials.toml` cannot sign for a desktop, and one device can be revoked alone.
//!
//! Header: `RD-ED25519 <device_id>.<timestamp>.<nonce>.<signature_base64url>`.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};
use rand::RngCore;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::auth_hmac::{canonical_message, NonceCache, MAX_CLOCK_SKEW_SECS};

pub const DEVICE_AUTH_SCHEME: &str = "RD-ED25519";
const SIGNATURE_DOMAIN: &str = "rushdino-device-v1";
const REGISTRATION_DOMAIN: &str = "rushdino-device-register-v1";
pub const DEVICE_ID_PREFIX: &str = "dev_";
/// Lifetime of a connect code made with `rushdino connect-code` or from a desktop.
pub const CONNECT_CODE_TTL_SECS: u64 = 15 * 60;
pub const MIN_CONNECT_TOKEN_LEN: usize = 20;
pub const MAX_CONNECT_TOKEN_LEN: usize = 128;
pub const MAX_DEVICE_NAME_LEN: usize = 64;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DeviceAuthError {
    #[error("malformed device Authorization header")]
    MalformedHeader,
    #[error("timestamp out of allowed window")]
    TimestampExpired,
    #[error("unknown or revoked device")]
    UnknownDevice,
    #[error("invalid device signature")]
    InvalidSignature,
    #[error("nonce already seen (replay attack)")]
    ReplayedNonce,
    #[error("nonce cache at capacity")]
    NonceCacheFull,
}

/// Parsed `RD-ED25519` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceToken {
    pub device_id: String,
    pub timestamp: u64,
    pub nonce: String,
    pub signature: String,
}

pub fn is_device_header(header_value: &str) -> bool {
    header_value
        .strip_prefix(DEVICE_AUTH_SCHEME)
        .is_some_and(|rest| rest.starts_with(' '))
}

pub fn parse_device_header(header_value: &str) -> Result<DeviceToken, DeviceAuthError> {
    let value = header_value
        .strip_prefix(DEVICE_AUTH_SCHEME)
        .and_then(|rest| rest.strip_prefix(' '))
        .ok_or(DeviceAuthError::MalformedHeader)?;
    let mut parts = value.splitn(4, '.');
    let (Some(device_id), Some(timestamp), Some(nonce), Some(signature)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(DeviceAuthError::MalformedHeader);
    };
    if !is_device_id(device_id) || nonce.is_empty() || signature.is_empty() {
        return Err(DeviceAuthError::MalformedHeader);
    }
    Ok(DeviceToken {
        device_id: device_id.to_owned(),
        timestamp: timestamp
            .parse()
            .map_err(|_| DeviceAuthError::MalformedHeader)?,
        nonce: nonce.to_owned(),
        signature: signature.to_owned(),
    })
}

/// What a device signs: `rushdino-device-v1:<device_id>:<operator canonical message>`.
pub fn device_canonical_message(
    device_id: &str,
    timestamp: u64,
    nonce: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> String {
    format!(
        "{SIGNATURE_DOMAIN}:{device_id}:{}",
        canonical_message(timestamp, nonce, method, path, body)
    )
}

/// The `Authorization` value for a request signed by `key` as `device_id`.
pub fn device_authorization(
    key: &SigningKey,
    device_id: &str,
    method: &str,
    path: &str,
    body: &[u8],
    timestamp: u64,
    nonce: &str,
) -> String {
    let message = device_canonical_message(device_id, timestamp, nonce, method, path, body);
    let signature = URL_SAFE_NO_PAD.encode(key.sign(message.as_bytes()).to_bytes());
    format!("{DEVICE_AUTH_SCHEME} {device_id}.{timestamp}.{nonce}.{signature}")
}

/// Convenience wrapper for callers holding raw 32-byte Ed25519 seed bytes.
pub fn device_authorization_from_seed(
    seed: &[u8; 32],
    device_id: &str,
    method: &str,
    path: &str,
    body: &[u8],
    timestamp: u64,
    nonce: &str,
) -> String {
    let key = SigningKey::from_bytes(seed);
    device_authorization(&key, device_id, method, path, body, timestamp, nonce)
}

/// Returns the base64url-encoded public key corresponding to a 32-byte Ed25519 seed.
pub fn public_key_from_seed(seed: &[u8; 32]) -> String {
    encode_public_key(&SigningKey::from_bytes(seed).verifying_key())
}

/// Verifies a device-signed request; `key_of` returns the key of a live (not revoked) device.
/// `path` is the request target as sent: path and query string. Returns the device id.
pub fn verify_device_request(
    header_value: &str,
    now_unix: u64,
    method: &str,
    path: &str,
    body: &[u8],
    key_of: impl FnOnce(&str) -> Option<VerifyingKey>,
    nonce_cache: &NonceCache,
) -> Result<String, DeviceAuthError> {
    let checked = precheck_device_request(header_value, now_unix, key_of)?;
    checked.verify(method, path, body, nonce_cache)
}

/// A device header whose shape, time and device passed: what is left needs the body.
#[derive(Debug)]
pub struct CheckedDeviceHeader {
    token: DeviceToken,
    key: VerifyingKey,
}

/// The checks that need no body: the header parses, its time is within the window and it names
/// a live device. A request that fails here is refused before its body is read.
pub fn precheck_device_request(
    header_value: &str,
    now_unix: u64,
    key_of: impl FnOnce(&str) -> Option<VerifyingKey>,
) -> Result<CheckedDeviceHeader, DeviceAuthError> {
    let token = parse_device_header(header_value)?;
    let diff = (now_unix as i64 - token.timestamp as i64).unsigned_abs();
    if diff > MAX_CLOCK_SKEW_SECS {
        return Err(DeviceAuthError::TimestampExpired);
    }
    let key = key_of(&token.device_id).ok_or(DeviceAuthError::UnknownDevice)?;
    Ok(CheckedDeviceHeader { token, key })
}

impl CheckedDeviceHeader {
    /// Checks the signature over the whole request, then spends its nonce. Returns the device id.
    pub fn verify(
        self,
        method: &str,
        path: &str,
        body: &[u8],
        nonce_cache: &NonceCache,
    ) -> Result<String, DeviceAuthError> {
        let Self { token, key } = self;
        let signature =
            decode_signature(&token.signature).ok_or(DeviceAuthError::InvalidSignature)?;
        let message = device_canonical_message(
            &token.device_id,
            token.timestamp,
            &token.nonce,
            method,
            path,
            body,
        );
        key.verify(message.as_bytes(), &signature)
            .map_err(|_| DeviceAuthError::InvalidSignature)?;
        nonce_cache
            .check_and_insert(&format!("{}:{}", token.device_id, token.nonce))
            .map_err(|error| match error {
                crate::auth_hmac::AuthError::ReplayedNonce => DeviceAuthError::ReplayedNonce,
                _ => DeviceAuthError::NonceCacheFull,
            })?;
        Ok(token.device_id)
    }
}

/// The message a desktop signs when it registers `public_key` with a connect token, proving it
/// holds the private key.
pub fn registration_message(token: &str, public_key: &str) -> String {
    format!("{REGISTRATION_DOMAIN}:{token}:{public_key}")
}

pub fn sign_registration(key: &SigningKey, token: &str) -> String {
    let public_key = encode_public_key(&key.verifying_key());
    URL_SAFE_NO_PAD.encode(
        key.sign(registration_message(token, &public_key).as_bytes())
            .to_bytes(),
    )
}

/// Checks a registration proof; returns the decoded key.
pub fn verify_registration(
    token: &str,
    public_key: &str,
    signature: &str,
) -> Result<VerifyingKey, DeviceAuthError> {
    let key = decode_public_key(public_key).ok_or(DeviceAuthError::InvalidSignature)?;
    let signature = decode_signature(signature).ok_or(DeviceAuthError::InvalidSignature)?;
    key.verify(
        registration_message(token, public_key).as_bytes(),
        &signature,
    )
    .map_err(|_| DeviceAuthError::InvalidSignature)?;
    Ok(key)
}

pub fn encode_public_key(key: &VerifyingKey) -> String {
    URL_SAFE_NO_PAD.encode(key.as_bytes())
}

/// A 32-byte Ed25519 public key in base64url, rejecting weak (small-order) points.
pub fn decode_public_key(encoded: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()?;
    let key = VerifyingKey::from_bytes(&bytes).ok()?;
    (!key.is_weak()).then_some(key)
}

fn decode_signature(encoded: &str) -> Option<Signature> {
    let bytes: [u8; 64] = URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()?;
    Some(Signature::from_bytes(&bytes))
}

pub fn is_device_id(value: &str) -> bool {
    value
        .strip_prefix(DEVICE_ID_PREFIX)
        .is_some_and(|rest| rest.len() == 20 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn new_device_id() -> String {
    let mut bytes = [0u8; 10];
    rand::rng().fill_bytes(&mut bytes);
    format!("{DEVICE_ID_PREFIX}{}", hex::encode(bytes))
}

/// A one-time connect token: 128 random bits in lowercase base32 (26 characters).
pub fn new_connect_token() -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    let mut out = String::with_capacity(26);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Tokens are what a connect code carries, a Railway `${{secret()}}` value or one made here.
pub fn is_connect_token(value: &str) -> bool {
    (MIN_CONNECT_TOKEN_LEN..=MAX_CONNECT_TOKEN_LEN).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The server keeps only this digest of a connect token.
pub fn connect_token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// 1..=64 printable characters after trimming.
pub fn clean_device_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()
        && name.chars().count() <= MAX_DEVICE_NAME_LEN
        && !name.chars().any(char::is_control))
    .then(|| name.to_owned())
}

#[cfg(test)]
#[path = "device_auth_tests.rs"]
mod tests;
