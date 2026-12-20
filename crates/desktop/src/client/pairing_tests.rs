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
    assert!(net.contains("port is open"));
    assert!(net.contains("https://box.ts.net"));

    let changed = format_connection_error(
        "https://203.0.113.7:28843",
        "error sending request: invalid peer certificate: certificate changed: the server's certificate does not match the one in the connect code",
    );
    assert!(changed.contains("different certificate"), "{changed}");
    assert!(changed.contains("connect-code"), "{changed}");
}

#[test]
fn a_server_must_speak_api_version_3() {
    let health = |value: serde_json::Value| -> HealthResponse {
        serde_json::from_value(value).expect("health")
    };
    assert!(
        check_server_compat(
            &health(serde_json::json!({ "status": "ok", "api_version": 3 })),
            true
        )
        .is_ok()
    );
    // Version 2 signs without the query string.
    let old = check_server_compat(
        &health(serde_json::json!({ "status": "ok", "api_version": 2 })),
        true,
    )
    .unwrap_err();
    assert!(old.contains("rushdino upgrade"), "{old}");
    let newer = check_server_compat(
        &health(
            serde_json::json!({ "status": "ok", "api_version": 4, "min_client_api_version": 4 }),
        ),
        true,
    )
    .unwrap_err();
    assert!(newer.contains("newer RushDino Desktop"), "{newer}");
}

#[test]
fn a_server_below_the_apps_api_level_is_behind_it() {
    use crate::client::backend::{DESKTOP_API_LEVEL, server_behind_app};
    let health = |value: serde_json::Value| -> HealthResponse {
        serde_json::from_value(value).expect("health")
    };
    // A server from before API levels sends none.
    assert!(server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_version": 3 })
    )));
    assert!(!server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_level": DESKTOP_API_LEVEL })
    )));
    assert!(!server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_level": DESKTOP_API_LEVEL + 1 })
    )));
}
