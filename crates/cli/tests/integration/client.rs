use std::time::Duration;

use rushdino_cli::client::{ApiClient, normalize_base_url, sign_header};
use rushdino_common::security::hmac::{NonceCache, verify_request};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

#[tokio::test]
async fn post_json_sends_idempotency_key_and_retries_transient_503_with_fresh_hmac() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let mut captured = Vec::<(Option<String>, Option<String>)>::new();
        for attempt in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            let mut key = None;
            let mut auth = None;
            for line in req.lines() {
                if let Some((name, val)) = line.split_once(':') {
                    match name.trim().to_ascii_lowercase().as_str() {
                        "idempotency-key" => key = Some(val.trim().to_owned()),
                        "authorization" => auth = Some(val.trim().to_owned()),
                        _ => {}
                    }
                }
            }
            captured.push((key, auth));

            let (status_line, body) = if attempt == 0 {
                ("503 Service Unavailable", r#"{"error":"try again"}"#)
            } else {
                ("200 OK", r#"{"ok":true}"#)
            };
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            let _ = stream.shutdown().await;
        }
        captured
    });

    let secret = hex::decode(TEST_SECRET).unwrap();
    let client = ApiClient::with_secret(&format!("http://{addr}"), secret).unwrap();
    let reply = client
        .post_json(
            "/api/chat",
            &json!({ "message": "hi" }),
            Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(reply["ok"], true);

    let captured = server.await.unwrap();
    assert_eq!(captured.len(), 2);
    assert!(captured[0].0.as_deref().is_some_and(|k| !k.is_empty()));
    assert_eq!(
        captured[0].0, captured[1].0,
        "retry must reuse Idempotency-Key"
    );
    assert_ne!(
        captured[0].1, captured[1].1,
        "retry must sign with fresh HMAC nonce"
    );
}
