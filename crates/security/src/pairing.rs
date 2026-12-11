//! Challenge-bound, desktop-initiated pairing store.
//!
//! Desktop generates a `request_secret` in memory and submits `sha256(request_secret)` as
//! `challenge_hash`, with the public key of its device key. The server returns a non-secret
//! verification code that the operator approves; only the desktop holding `request_secret` can
//! complete the exchange over Tailscale TLS, which registers that public key.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use rand::Rng;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use thiserror::Error;

/// Lifetime of an uncompleted pairing request.
pub const PAIRING_TTL: Duration = Duration::from_secs(120);
/// Maximum concurrent in-memory pairing requests; new requests fail rather than evicting live ones.
pub const MAX_PENDING_PAIRINGS: usize = 5;
pub const MAX_DEVICE_NAME_LEN: usize = 64;
pub const MIN_REQUEST_SECRET_LEN: usize = 32;
pub const MAX_REQUEST_SECRET_LEN: usize = 256;

const REQUEST_ID_PREFIX: &str = "rdpr_";
const CODE_ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LEN: usize = 6;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PairingError {
    #[error("device name must be 1..={MAX_DEVICE_NAME_LEN} printable characters")]
    InvalidDeviceName,
    #[error("challenge_hash must be a 64-character SHA-256 hex digest")]
    InvalidChallengeHash,
    #[error("too many pairing requests pending; wait for them to expire or deny one")]
    TooManyPending,
    #[error("pairing code must be 6 alphanumeric characters")]
    InvalidCode,
    #[error("pairing request not found or already handled")]
    NotFound,
    #[error("pairing request unauthorized or expired")]
    Unauthorized,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedPairing {
    pub request_id: String,
    pub code: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairingView {
    pub request_id: String,
    pub code: String,
    pub device_name: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingDecision {
    pub request_id: String,
    pub code: String,
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompleteOutcome {
    Pending,
    Denied,
    Approved {
        device_name: String,
        public_key: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PairingState {
    Pending,
    Approved,
    Denied,
}

struct PendingPairing {
    request_id: String,
    code_normalized: String,
    code_display: String,
    device_name: String,
    challenge_hash: [u8; 32],
    public_key: String,
    state: PairingState,
    expires_at: Instant,
}

/// Bounded in-memory store for active desktop pairing handshakes.
pub struct PairingStore {
    ttl: Duration,
    entries: Mutex<Vec<PendingPairing>>,
}

impl Default for PairingStore {
    fn default() -> Self {
        Self::new(PAIRING_TTL)
    }
}

impl PairingStore {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(Vec::new()),
        }
    }

    /// `public_key` is what approving registers; the caller has checked it is a device key.
    pub fn start(
        &self,
        device_name: &str,
        challenge_hash_hex: &str,
        public_key: &str,
    ) -> Result<StartedPairing, PairingError> {
        self.start_at(device_name, challenge_hash_hex, public_key, Instant::now())
    }

    pub fn start_at(
        &self,
        device_name: &str,
        challenge_hash_hex: &str,
        public_key: &str,
        now: Instant,
    ) -> Result<StartedPairing, PairingError> {
        let device_name = validate_device_name(device_name)?;
        let challenge_hash = decode_challenge_hash(challenge_hash_hex)?;
        let mut entries = self.lock();
        prune_expired(&mut entries, now);

        if entries.len() >= MAX_PENDING_PAIRINGS {
            return Err(PairingError::TooManyPending);
        }

        let request_id = format!(
            "{REQUEST_ID_PREFIX}{}",
            hex::encode(rand::random::<[u8; 16]>())
        );
        let code_normalized = generate_unique_code(&entries);
        let code_display = format!("{}-{}", &code_normalized[..3], &code_normalized[3..]);
        let expires_at = now + self.ttl;

        entries.push(PendingPairing {
            request_id: request_id.clone(),
            code_normalized,
            code_display: code_display.clone(),
            device_name,
            challenge_hash,
            public_key: public_key.to_owned(),
            state: PairingState::Pending,
            expires_at,
        });

        Ok(StartedPairing {
            request_id,
            code: code_display,
            expires_in_secs: self.ttl.as_secs().max(1),
        })
    }

    pub fn list_pending(&self) -> Vec<PendingPairingView> {
        self.list_pending_at(Instant::now())
    }

    pub fn list_pending_at(&self, now: Instant) -> Vec<PendingPairingView> {
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        entries
            .iter()
            .filter(|entry| entry.state == PairingState::Pending)
            .map(|entry| PendingPairingView {
                request_id: entry.request_id.clone(),
                code: entry.code_display.clone(),
                device_name: entry.device_name.clone(),
                expires_in_secs: remaining_secs(entry.expires_at, now),
            })
            .collect()
    }

    pub fn approve(&self, code: &str) -> Result<PairingDecision, PairingError> {
        self.decide_at(code, PairingState::Approved, Instant::now())
    }

    pub fn approve_at(&self, code: &str, now: Instant) -> Result<PairingDecision, PairingError> {
        self.decide_at(code, PairingState::Approved, now)
    }

    pub fn deny(&self, code: &str) -> Result<PairingDecision, PairingError> {
        self.decide_at(code, PairingState::Denied, Instant::now())
    }

    pub fn deny_at(&self, code: &str, now: Instant) -> Result<PairingDecision, PairingError> {
        self.decide_at(code, PairingState::Denied, now)
    }

    fn decide_at(
        &self,
        code: &str,
        next_state: PairingState,
        now: Instant,
    ) -> Result<PairingDecision, PairingError> {
        let normalized = normalize_code(code)?;
        let mut entries = self.lock();
        prune_expired(&mut entries, now);

        let mut matched_idx = None;
        for (idx, entry) in entries.iter().enumerate() {
            let is_match = bool::from(
                entry
                    .code_normalized
                    .as_bytes()
                    .ct_eq(normalized.as_bytes()),
            );
            if is_match && entry.state == PairingState::Pending && matched_idx.is_none() {
                matched_idx = Some(idx);
            }
        }

        let idx = matched_idx.ok_or(PairingError::NotFound)?;
        entries[idx].state = next_state;
        Ok(PairingDecision {
            request_id: entries[idx].request_id.clone(),
            code: entries[idx].code_display.clone(),
            device_name: entries[idx].device_name.clone(),
        })
    }

    pub fn complete(
        &self,
        request_id: &str,
        request_secret: &str,
    ) -> Result<CompleteOutcome, PairingError> {
        self.complete_at(request_id, request_secret, Instant::now())
    }

    pub fn complete_at(
        &self,
        request_id: &str,
        request_secret: &str,
        now: Instant,
    ) -> Result<CompleteOutcome, PairingError> {
        if !(MIN_REQUEST_SECRET_LEN..=MAX_REQUEST_SECRET_LEN).contains(&request_secret.len()) {
            return Err(PairingError::Unauthorized);
        }
        let computed: [u8; 32] = Sha256::digest(request_secret.as_bytes()).into();

        let mut entries = self.lock();
        prune_expired(&mut entries, now);

        let mut matched_idx = None;
        for (idx, entry) in entries.iter().enumerate() {
            if entry.request_id == request_id && bool::from(computed.ct_eq(&entry.challenge_hash)) {
                matched_idx = Some(idx);
            }
        }

        let idx = matched_idx.ok_or(PairingError::Unauthorized)?;
        match entries[idx].state {
            PairingState::Pending => Ok(CompleteOutcome::Pending),
            PairingState::Denied => {
                entries.remove(idx);
                Ok(CompleteOutcome::Denied)
            }
            PairingState::Approved => {
                let entry = entries.remove(idx);
                Ok(CompleteOutcome::Approved {
                    device_name: entry.device_name,
                    public_key: entry.public_key,
                })
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<PendingPairing>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn prune_expired(entries: &mut Vec<PendingPairing>, now: Instant) {
    entries.retain(|entry| entry.expires_at > now);
}

fn remaining_secs(expires_at: Instant, now: Instant) -> u64 {
    expires_at.saturating_duration_since(now).as_secs().max(1)
}

fn validate_device_name(raw: &str) -> Result<String, PairingError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_DEVICE_NAME_LEN
        || trimmed.chars().any(char::is_control)
    {
        return Err(PairingError::InvalidDeviceName);
    }
    Ok(trimmed.to_owned())
}

fn decode_challenge_hash(raw: &str) -> Result<[u8; 32], PairingError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 {
        return Err(PairingError::InvalidChallengeHash);
    }
    let decoded = hex::decode(trimmed).map_err(|_| PairingError::InvalidChallengeHash)?;
    decoded
        .try_into()
        .map_err(|_| PairingError::InvalidChallengeHash)
}

fn normalize_code(raw: &str) -> Result<String, PairingError> {
    let normalized: String = raw
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != '-')
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    if normalized.len() != CODE_LEN
        || !normalized
            .as_bytes()
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(PairingError::InvalidCode);
    }
    Ok(normalized)
}

fn generate_unique_code(existing: &[PendingPairing]) -> String {
    let mut rng = rand::rng();
    loop {
        let mut buf = String::with_capacity(CODE_LEN);
        for _ in 0..CODE_LEN {
            let idx = rng.random_range(0..CODE_ALPHABET.len());
            buf.push(CODE_ALPHABET[idx] as char);
        }
        if existing.iter().all(|entry| entry.code_normalized != buf) {
            return buf;
        }
    }
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
