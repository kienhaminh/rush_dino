use std::path::Path;

use rushdino_common::security::{
    hmac::{AuthError, NonceCache, canonical_message, compute_hmac, verify_request},
    validation::{validate_path, validate_url_async},
};
use sha2::{Digest, Sha256};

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
fn hmac_rejects_expired_timestamps_and_replays_while_preserving_capacity() {
    let cache = NonceCache::new();
    let now = 1_700_000_000;
    assert!(matches!(
        verify(&token(now - 120, "expired"), now, &cache),
        Err(AuthError::TimestampExpired)
    ));

    assert!(verify(&token(now, "reused"), now, &cache).is_ok());
    assert!(matches!(
        verify(&token(now + 1, "reused"), now + 1, &cache),
        Err(AuthError::ReplayedNonce)
    ));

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

    // Invalid signatures (both malformed base64 and valid-base64 wrong MAC) never consume nonce slots.
    let small_cache = NonceCache::with_capacity(8);
    let wrong_secret = b"wrong-secret-key-32-bytes-xxxxxx";
    for n in 0..16 {
        let nonce = format!("invalid-{n}");
        let bad = if n % 2 == 0 {
            format!("HMAC-SHA256 {now}.{nonce}.!")
        } else {
            let wrong_sig = compute_hmac(
                wrong_secret,
                &canonical_message(now, &nonce, "POST", "/api/chat", b"{}"),
            );
            format!("HMAC-SHA256 {now}.{nonce}.{wrong_sig}")
        };
        assert!(matches!(
            verify(&bad, now, &small_cache),
            Err(AuthError::InvalidSignature)
        ));
    }
    assert!(verify(&token(now, "invalid-0"), now, &small_cache).is_ok());
    assert!(verify(&token(now, "invalid-1"), now, &small_cache).is_ok());

    // Empty body matches canonical SHA-256 of empty bytes.
    let empty_digest = hex::encode(Sha256::digest(b""));
    let msg = canonical_message(now, "empty-nonce", "GET", "/api/health", b"");
    assert!(msg.ends_with(&empty_digest));
    let sig = compute_hmac(secret(), &msg);
    let empty_header = format!("HMAC-SHA256 {now}.empty-nonce.{sig}");
    assert!(
        verify_request(
            &empty_header,
            now,
            "GET",
            "/api/health",
            b"",
            secret(),
            &cache
        )
        .is_ok()
    );
}

#[test]
fn hmac_full_cache_refuses_overflow_without_forgetting_live_replays() {
    let cache = NonceCache::with_capacity(8);
    let now = 1_700_000_000;
    for n in 0..8 {
        assert!(verify(&token(now, &format!("valid-{n}")), now, &cache).is_ok());
    }
    assert!(matches!(
        verify(&token(now, "overflow"), now, &cache),
        Err(AuthError::NonceCacheFull)
    ));
    assert!(matches!(
        verify(&token(now, "valid-0"), now, &cache),
        Err(AuthError::ReplayedNonce)
    ));
}

#[test]
fn path_validation_blocks_traversal_and_allows_symlinked_roots() {
    assert!(validate_path(Path::new("/tmp/../../etc/passwd"), &[std::env::temp_dir()]).is_err());

    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("notes.txt"), "x").unwrap();
    let link = dir.path().join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_dir(&real, &link) {
        if error.raw_os_error() == Some(1314) {
            return;
        }
        panic!("cannot create test symlink: {error}");
    }

    let allowed = validate_path(&link.join("notes.txt"), std::slice::from_ref(&link));
    assert_eq!(
        allowed.unwrap(),
        real.canonicalize().unwrap().join("notes.txt")
    );
    assert!(validate_path(dir.path(), std::slice::from_ref(&link)).is_err());
}

#[tokio::test]
async fn url_validation_blocks_loopback_private_and_metadata_ranges() {
    for (case, url, allowed) in [
        ("localhost", "http://localhost/admin", false),
        ("public ip", "http://8.8.8.8/dns", true),
        ("loopback ip", "http://127.0.0.1/secret", false),
        (
            "ipv4-mapped loopback",
            "http://[::ffff:127.0.0.1]/admin",
            false,
        ),
        ("unspecified ipv4", "http://0.0.0.0/admin", false),
        (
            "aws metadata",
            "http://169.254.169.254/latest/meta-data",
            false,
        ),
        (
            "alibaba metadata",
            "http://100.100.100.200/latest/meta-data",
            false,
        ),
    ] {
        let result = validate_url_async(url, &[]).await;
        assert_eq!(result.is_ok(), allowed, "{case}: {result:?}");
    }
}
