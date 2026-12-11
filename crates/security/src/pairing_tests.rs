use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::*;

const KEY: &str = "device-public-key";

fn challenge(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

#[test]
fn challenge_bound_pairing_succeeds_once_and_rejects_replay() {
    let store = PairingStore::default();
    let now = Instant::now();
    let secret = "desktop-secret-material-at-least-32-bytes";
    let started = store
        .start_at("MacBook Pro", &challenge(secret), KEY, now)
        .expect("start pairing");
    assert!(started.request_id.starts_with("rdpr_"));
    assert_eq!(started.code.len(), 7);
    assert_eq!(started.code.chars().nth(3), Some('-'));
    assert_eq!(started.expires_in_secs, PAIRING_TTL.as_secs());

    let pending = store.list_pending_at(now);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].device_name, "MacBook Pro");
    assert_eq!(pending[0].code, started.code);

    assert_eq!(
        store
            .complete_at(&started.request_id, secret, now)
            .expect("pending check"),
        CompleteOutcome::Pending
    );

    let compact_lower = started.code.replace('-', "").to_ascii_lowercase();
    let decision = store
        .approve_at(&compact_lower, now)
        .expect("approve lowercase compact code");
    assert_eq!(decision.request_id, started.request_id);
    assert!(store.list_pending_at(now).is_empty());

    // Wrong secret fails even after approval and does NOT consume the entry.
    assert_eq!(
        store.complete_at(
            &started.request_id,
            "wrong-secret-material-at-least-32-bytes",
            now
        ),
        Err(PairingError::Unauthorized)
    );
    assert_eq!(
        store.complete_at("rdpr_nonexistent", secret, now),
        Err(PairingError::Unauthorized)
    );

    // Real secret succeeds once.
    assert_eq!(
        store.complete_at(&started.request_id, secret, now),
        Ok(CompleteOutcome::Approved {
            device_name: "MacBook Pro".to_owned(),
            public_key: KEY.to_owned(),
        })
    );

    // Replaying complete fails.
    assert_eq!(
        store.complete_at(&started.request_id, secret, now),
        Err(PairingError::Unauthorized)
    );
}

#[test]
fn deny_consumes_on_complete_and_blocks_reapproval() {
    let store = PairingStore::default();
    let now = Instant::now();
    let secret = "another-desktop-secret-material-32-bytes";
    let started = store
        .start_at("Workstation", &challenge(secret), KEY, now)
        .expect("start");

    let decision = store.deny_at(&started.code, now).expect("deny");
    assert_eq!(decision.device_name, "Workstation");
    assert_eq!(
        store.approve_at(&started.code, now),
        Err(PairingError::NotFound)
    );
    assert_eq!(
        store.complete_at(&started.request_id, secret, now),
        Ok(CompleteOutcome::Denied)
    );
    assert_eq!(
        store.complete_at(&started.request_id, secret, now),
        Err(PairingError::Unauthorized)
    );
}

#[test]
fn expired_requests_cannot_be_approved_or_completed() {
    let ttl = Duration::from_secs(60);
    let store = PairingStore::new(ttl);
    let now = Instant::now();
    let secret = "expiry-test-secret-material-32-bytes-long";

    let started = store
        .start_at("Linux Desktop", &challenge(secret), KEY, now)
        .expect("start");
    assert_eq!(
        store.approve_at(&started.code, now + ttl),
        Err(PairingError::NotFound)
    );
    assert_eq!(
        store.complete_at(&started.request_id, secret, now + ttl),
        Err(PairingError::Unauthorized)
    );
    assert!(store.list_pending_at(now + ttl).is_empty());
}

#[test]
fn pending_limit_rejects_overflow_without_evicting_live_requests() {
    let store = PairingStore::default();
    let now = Instant::now();
    let mut first = None;
    for idx in 0..MAX_PENDING_PAIRINGS {
        let secret = format!("secret-number-{idx}-padding-to-reach-32-bytes");
        let started = store
            .start_at(&format!("Device {idx}"), &challenge(&secret), KEY, now)
            .expect("within limit");
        if first.is_none() {
            first = Some((started, secret));
        }
    }

    let overflow_secret = "overflow-secret-padding-to-reach-32-bytes";
    assert_eq!(
        store.start_at("Overflow", &challenge(overflow_secret), KEY, now),
        Err(PairingError::TooManyPending)
    );

    let (first_started, first_secret) = first.unwrap();
    store
        .approve_at(&first_started.code, now)
        .expect("first entry was not evicted");
    assert_eq!(
        store.complete_at(&first_started.request_id, &first_secret, now),
        Ok(CompleteOutcome::Approved {
            device_name: "Device 0".to_owned(),
            public_key: KEY.to_owned(),
        })
    );
}

#[test]
fn validates_inputs() {
    let store = PairingStore::default();
    let now = Instant::now();
    let valid_hash = challenge("valid-secret-material-at-least-32-bytes");

    assert_eq!(
        store.start_at("   ", &valid_hash, KEY, now),
        Err(PairingError::InvalidDeviceName)
    );
    assert_eq!(
        store.start_at(&"a".repeat(MAX_DEVICE_NAME_LEN + 1), &valid_hash, KEY, now),
        Err(PairingError::InvalidDeviceName)
    );
    assert_eq!(
        store.start_at("Bad\nName", &valid_hash, KEY, now),
        Err(PairingError::InvalidDeviceName)
    );
    assert_eq!(
        store.start_at("Valid", "abcd", KEY, now),
        Err(PairingError::InvalidChallengeHash)
    );
    assert_eq!(
        store.start_at("Valid", &"z".repeat(64), KEY, now),
        Err(PairingError::InvalidChallengeHash)
    );
    assert_eq!(store.approve_at("ABC", now), Err(PairingError::InvalidCode));
    assert_eq!(
        store.complete_at("rdpr_1", "short", now),
        Err(PairingError::Unauthorized)
    );
}
