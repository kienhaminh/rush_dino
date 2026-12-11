//! How the desktop signs requests. The local server it launches (and `RUSHDINO_URL` with
//! `RUSH_DINO_API_SECRET`) use the operator HMAC secret; a remote server knows this desktop by
//! its own Ed25519 device key, registered with a connect code or a pairing code.
//!
//! Device signatures match `crates/security/src/device_auth.rs`; the vectors in the tests pin
//! both sides.

use std::fmt;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signer as _, SigningKey};
use rand::RngCore;

use crate::client::keychain::SECRET_STORE_LABEL;
use crate::client::signer::Signer;

const DEVICE_AUTH_SCHEME: &str = "RD-ED25519";
const SIGNATURE_DOMAIN: &str = "rushdino-device-v1";
const REGISTRATION_DOMAIN: &str = "rushdino-device-register-v1";
/// Stored text of a device credential: `ed25519:<device id>:<key seed hex>`. Anything else
/// is an operator secret in hex (what desktops saved before device keys).
const STORED_DEVICE_PREFIX: &str = "ed25519:";

#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    /// The operator HMAC secret.
    Operator(Vec<u8>),
    /// This desktop's own key, registered on the server as `device_id`.
    Device {
        device_id: String,
        key: Box<SigningKey>,
    },
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Operator(_) => f.write_str("Credential::Operator(..)"),
            Self::Device { device_id, .. } => f
                .debug_struct("Credential::Device")
                .field("device_id", device_id)
                .finish_non_exhaustive(),
        }
    }
}

impl Credential {
    pub fn operator_hex(secret_hex: &str) -> Result<Self, String> {
        Signer::decode_hex(secret_hex).map(Self::Operator)
    }

    /// Reads what the secret store holds for a server profile.
    pub fn from_stored(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let Some(rest) = text.strip_prefix(STORED_DEVICE_PREFIX) else {
            return Self::operator_hex(text);
        };
        let malformed = || {
            format!(
                "The device key saved in {SECRET_STORE_LABEL} is damaged. Remove this server and connect again."
            )
        };
        let (device_id, seed_hex) = rest.split_once(':').ok_or_else(malformed)?;
        let seed: [u8; 32] = hex::decode(seed_hex)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(malformed)?;
        if device_id.is_empty() {
            return Err(malformed());
        }
        Ok(Self::Device {
            device_id: device_id.to_owned(),
            key: Box::new(SigningKey::from_bytes(&seed)),
        })
    }

    /// The text kept in the credential store; [`Self::from_stored`] reads it back.
    pub fn to_stored(&self) -> String {
        match self {
            Self::Operator(secret) => hex::encode(secret),
            Self::Device { device_id, key } => format!(
                "{STORED_DEVICE_PREFIX}{device_id}:{}",
                hex::encode(key.to_bytes())
            ),
        }
    }

    pub fn is_device(&self) -> bool {
        matches!(self, Self::Device { .. })
    }

    /// The `Authorization` header value for one request.
    pub fn authorization(&self, method: &str, path: &str, body: &[u8]) -> String {
        match self {
            Self::Operator(secret) => Signer::authorization(secret, method, path, body),
            Self::Device { device_id, key } => {
                let (timestamp, nonce) = Signer::timestamp_and_nonce();
                device_authorization(key, device_id, method, path, body, timestamp, &nonce)
            }
        }
    }
}

/// A new device key from the OS random source.
pub fn new_device_key() -> SigningKey {
    let mut seed = [0u8; 32];
    rand::rng().fill_bytes(&mut seed);
    SigningKey::from_bytes(&seed)
}

/// The public half of `key` as the server stores it: base64url without padding.
pub fn public_key_text(key: &SigningKey) -> String {
    URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes())
}

/// `RD-ED25519 <device_id>.<timestamp>.<nonce>.<signature>`, signing
/// `rushdino-device-v1:<device_id>:<operator canonical message>`.
pub fn device_authorization(
    key: &SigningKey,
    device_id: &str,
    method: &str,
    path: &str,
    body: &[u8],
    timestamp: u64,
    nonce: &str,
) -> String {
    let message = format!(
        "{SIGNATURE_DOMAIN}:{device_id}:{}",
        Signer::canonical_message(timestamp, nonce, method, path, body)
    );
    let signature = URL_SAFE_NO_PAD.encode(key.sign(message.as_bytes()).to_bytes());
    format!("{DEVICE_AUTH_SCHEME} {device_id}.{timestamp}.{nonce}.{signature}")
}

/// Proof that this desktop holds `key` when it registers with a connect `token`: a signature
/// over `rushdino-device-register-v1:<token>:<public key>`.
pub fn registration_signature(key: &SigningKey, token: &str) -> String {
    let message = format!("{REGISTRATION_DOMAIN}:{token}:{}", public_key_text(key));
    URL_SAFE_NO_PAD.encode(key.sign(message.as_bytes()).to_bytes())
}

#[cfg(test)]
#[path = "credential_tests.rs"]
mod tests;
