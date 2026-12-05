use super::*;

fn secret() -> &'static [u8] {
    b"test-secret-key-32-bytes-xxxxxxxx"
}

fn token(ts: u64, nonce: &str) -> String {
    let sig = compute_hmac(
        secret(),
        &canonical_message(ts, nonce, "POST", "/api/chat", b"{}"),
    );
    format!("HMAC-SHA256 {ts}.{nonce}.{sig}")
}

fn verify(header: &str, now: u64, cache: &NonceCache) -> Result<(), AuthError> {
    verify_request(header, now, "POST", "/api/chat", b"{}", secret(), cache)
}

#[test]
fn expired_timestamp_rejected() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    assert!(matches!(
        verify(&token(now - 120, "expired"), now, &cache),
        Err(AuthError::TimestampExpired)
    ));
}

#[test]
fn replay_rejected() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    assert!(verify(&token(now, "reused"), now, &cache).is_ok());
    assert!(matches!(
        verify(&token(now + 1, "reused"), now + 1, &cache),
        Err(AuthError::ReplayedNonce)
    ));
}

#[test]
fn concurrent_replays_admit_exactly_one_request() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    let header = token(now, "concurrent");
    let admitted = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..16)
            .map(|_| scope.spawn(|| verify(&header, now, &cache).is_ok()))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .filter(|ok| *ok)
            .count()
    });
    assert_eq!(admitted, 1);
}

#[test]
fn invalid_signatures_do_not_consume_nonces_or_capacity() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    for n in 0..20_000 {
        let header = format!("HMAC-SHA256 {now}.invalid-{n}.!");
        assert!(matches!(
            verify(&header, now, &cache),
            Err(AuthError::InvalidSignature)
        ));
    }
    assert!(verify(&token(now, "invalid-0"), now, &cache).is_ok());
    let valid = token(now, "wrong-body");
    assert!(matches!(
        verify_request(
            &valid,
            now,
            "POST",
            "/api/chat",
            b"changed",
            secret(),
            &cache
        ),
        Err(AuthError::InvalidSignature)
    ));
    assert!(verify(&valid, now, &cache).is_ok());
}

#[test]
fn a_full_cache_refuses_new_requests_without_forgetting_live_replays() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    for n in 0..16_384 {
        assert!(verify(&token(now, &format!("valid-{n}")), now, &cache).is_ok());
    }
    assert!(verify(&token(now, "overflow"), now, &cache).is_err());
    assert!(matches!(
        verify(&token(now, "valid-0"), now, &cache),
        Err(AuthError::ReplayedNonce)
    ));
}

#[test]
fn empty_body_uses_precomputed_sha256_digest() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    let empty_digest = hex::encode(Sha256::digest(b""));
    assert_eq!(EMPTY_SHA256_HEX, empty_digest);
    let msg = canonical_message(now, "empty-nonce", "GET", "/api/health", b"");
    assert!(msg.ends_with(&empty_digest));
    let sig = compute_hmac(secret(), &msg);
    let header = format!("HMAC-SHA256 {now}.empty-nonce.{sig}");
    assert!(verify_request(&header, now, "GET", "/api/health", b"", secret(), &cache).is_ok());
}
