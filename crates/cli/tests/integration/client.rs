use rushdino_cli::client::{normalize_base_url, sign_header};
use rushdino_common::security::hmac::{NonceCache, verify_request};

const TEST_SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn normalizes_urls_and_rejects_blank_or_invalid_schemes() {
    assert_eq!(
        normalize_base_url("http://127.0.0.1:28848/").unwrap(),
        "http://127.0.0.1:28848"
    );
    assert_eq!(
        normalize_base_url("  https://dino.example.com/// ").unwrap(),
        "https://dino.example.com"
    );
    assert!(normalize_base_url("   ").is_err());
    assert!(normalize_base_url("ftp://dino.example.com").is_err());
}

#[test]
fn sign_header_produces_valid_operator_hmac_verified_by_security() {
    let secret = hex::decode(TEST_SECRET).unwrap();
    let now = 1_700_000_000;
    let body = br#"{"message":"hi"}"#;
    let header = sign_header(&secret, now, "POST", "/api/chat", body);

    let cache = NonceCache::new();
    verify_request(&header, now, "POST", "/api/chat", body, &secret, &cache)
        .expect("signature must verify cleanly");
    assert!(
        verify_request(&header, now, "POST", "/api/chat", body, &secret, &cache).is_err(),
        "replayed nonce must be rejected"
    );
}
