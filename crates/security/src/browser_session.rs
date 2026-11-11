//! Browser sessions for the operator's web workspace (ADR 0063): a short-lived, one-time launch
//! token that only an operator channel hands out becomes a signed session credential.
//!
//! Neither credential is a caller token or an HMAC signature, and neither verifies as the other.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const LAUNCH_TOKEN_PREFIX: &str = "rdlt_";
/// How long an unredeemed launch token stays valid.
pub const LAUNCH_TOKEN_TTL: Duration = Duration::from_secs(120);
/// How long a browser session lasts after its launch.
pub const SESSION_TTL_SECS: u64 = 30 * 24 * 60 * 60;
const SESSION_PREFIX: &str = "rdbs2";
const SESSION_KEY_LABEL: &str = "rushdino browser session v2";
/// Unredeemed launch tokens kept at once; the oldest is dropped beyond this.
const MAX_PENDING: usize = 64;

/// Launch tokens waiting to be redeemed, held by their SHA-256 digest.
pub struct LaunchTokens {
    ttl: Duration,
    pending: Mutex<HashMap<[u8; 32], Instant>>,
}

impl Default for LaunchTokens {
    fn default() -> Self {
        Self::new(LAUNCH_TOKEN_TTL)
    }
}

impl LaunchTokens {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            pending: Mutex::new(HashMap::new()),
        }
    }

    /// A fresh token, valid once until the TTL passes.
    pub fn issue(&self) -> String {
        let token = format!(
            "{LAUNCH_TOKEN_PREFIX}{}",
            hex::encode(rand::random::<[u8; 32]>())
        );
        let now = Instant::now();
        let mut pending = self.lock();
        pending.retain(|_, expires| *expires > now);
        while pending.len() >= MAX_PENDING {
            let oldest = pending
                .iter()
                .min_by_key(|(_, expires)| **expires)
                .map(|(digest, _)| *digest);
            match oldest {
                Some(digest) => pending.remove(&digest),
                None => break,
            };
        }
        pending.insert(digest(&token), now + self.ttl);
        token
    }

    /// Consumes `token`: true only the first time, and only before it expires.
    pub fn redeem(&self, token: &str) -> bool {
        if !token.starts_with(LAUNCH_TOKEN_PREFIX) {
            return false;
        }
        let now = Instant::now();
        let mut pending = self.lock();
        pending.retain(|_, expires| *expires > now);
        pending.remove(&digest(token)).is_some()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], Instant>> {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Signs and checks browser session values. Derived from the operator's API secret, so sessions
/// survive a restart and end when the secret changes.
pub struct SessionKey([u8; 32]);

impl SessionKey {
    pub fn derive(api_secret: &[u8]) -> Self {
        Self(mac(api_secret, SESSION_KEY_LABEL))
    }

    /// A session credential valid for [`SESSION_TTL_SECS`] from `now_unix`.
    pub fn issue(&self, now_unix: u64) -> String {
        let expires = now_unix + SESSION_TTL_SECS;
        let id = hex::encode(rand::random::<[u8; 16]>());
        let body = format!("{SESSION_PREFIX}.{expires}.{id}");
        let signature = hex::encode(mac(&self.0, &body));
        format!("{body}.{signature}")
    }

    /// Whether `value` is a session this key issued that has not expired at `now_unix`.
    pub fn verify(&self, value: &str, now_unix: u64) -> bool {
        let Some((body, signature)) = value.rsplit_once('.') else {
            return false;
        };
        let mut parts = body.split('.');
        let (Some(SESSION_PREFIX), Some(expires), Some(id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        let Ok(expires) = expires.parse::<u64>() else {
            return false;
        };
        let Ok(signature) = hex::decode(signature) else {
            return false;
        };
        let expected = mac(&self.0, body);
        id.len() == 32
            && bool::from(expected.as_slice().ct_eq(signature.as_slice()))
            && expires > now_unix
    }
}

fn mac(key: &[u8], message: &str) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(message.as_bytes());
    mac.finalize().into_bytes().into()
}

fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

#[cfg(test)]
#[path = "browser_session_tests.rs"]
mod tests;
