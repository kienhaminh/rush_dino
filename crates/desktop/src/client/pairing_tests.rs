use sha2::{Digest, Sha256};

use super::*;

#[test]
fn generate_challenge_hashes_request_secret() {
    let (secret_a, hash_a) = generate_challenge();
    let (secret_b, _) = generate_challenge();
    assert_eq!(secret_a.len(), 64);
    assert_eq!(hash_a.len(), 64);
    assert_ne!(secret_a, secret_b);
    assert_eq!(hash_a, hex::encode(Sha256::digest(secret_a.as_bytes())));
}

#[test]
fn format_connection_error_gives_actionable_guidance() {
    let clock = format_connection_error("https://box.ts.net", "HTTP 401: timestamp out of window");
    assert!(clock.contains("clock"));

    let sig = format_connection_error("https://box.ts.net", "HTTP 401: invalid signature");
    assert!(sig.contains("pair"));

    let net = format_connection_error(
        "https://box.ts.net",
        "error sending request: connection refused",
    );
    assert!(net.contains("Tailscale"));
    assert!(net.contains("https://box.ts.net"));
}
