#[path = "support/orchestration_http.rs"]
mod http;

use http::{read_request, run_cli, signature_is_valid, write_cli_config, write_json, SECRET};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::net::TcpListener;

#[tokio::test]
async fn submit_retains_exact_envelope_and_retry_survives_a_lost_ack() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let server = tokio::spawn(async move {
        let mut captured = Vec::new();
        for attempt in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            captured.push(read_request(&mut stream).await.unwrap());
            if attempt == 0 {
                // Simulate admission followed by a lost receipt response.
                drop(stream);
                continue;
            }
            let command: Value = serde_json::from_slice(&captured[0].body).unwrap();
            let response = json!({
                "schemaVersion": 1,
                "receipt": {"receiptId": "receipt-1", "commandId": command["commandId"]},
                "workId": command["workId"],
                "runId": null,
                "revisionId": null,
                "workVersion": 1,
                "eventCursor": 1,
                "replayed": true
            });
            write_json(&mut stream, &response).await.unwrap();
        }
        captured
    });

    let envelope = home.path().join("inflight").join("create-work.json");
    let envelope_string = envelope.to_str().unwrap();
    let submit_args = [
        "orchestration",
        "work",
        "submit",
        "--request",
        "Add a status endpoint",
        "--objective",
        "Keep the pilot read-only",
        "--criteria",
        "GET returns the current snapshot",
        "--criteria",
        "Unknown work IDs remain hidden",
        "--workspace-profile-id",
        "project",
        "--base-ref",
        "dev",
        "--scope-profile-id",
        "local",
        "--budget-profile-id",
        "small",
        "--conversation-id",
        "conversation-fixture",
        "--envelope",
        envelope_string,
    ];
    let submit = run_cli(home.path(), &submit_args).await;
    assert!(!submit.status.success());
    let stderr = String::from_utf8_lossy(&submit.stderr);
    assert!(stderr.contains("retained envelope:"), "{stderr}");
    assert!(stderr.contains(envelope_string), "{stderr}");
    assert!(!stderr.contains(SECRET));
    assert!(envelope.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&envelope).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let retained_bytes = std::fs::read(&envelope).unwrap();
    let retained: Value = serde_json::from_slice(&retained_bytes).unwrap();
    assert_eq!(retained["schemaVersion"], 1);
    assert_eq!(retained["expectedWorkVersion"], 0);
    assert_eq!(retained["expectedRevisionId"], Value::Null);
    assert_eq!(retained["objective"], "Keep the pilot read-only");
    assert_eq!(retained["criteria"].as_array().unwrap().len(), 2);
    assert_eq!(retained["conversationId"], "conversation-fixture");
    assert!(retained["commandId"]
        .as_str()
        .unwrap()
        .parse::<uuid::Uuid>()
        .is_ok());
    assert!(retained["workId"].as_str().unwrap().starts_with("work_"));

    let retry = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "retry",
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let response: Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(response["workId"], retained["workId"]);
    assert_eq!(response["receipt"]["commandId"], retained["commandId"]);
    assert_eq!(response["schemaVersion"], 1);
    assert_eq!(response["runId"], Value::Null);
    assert_eq!(response["revisionId"], Value::Null);
    assert_eq!(response["workVersion"], 1);
    assert_eq!(response["eventCursor"], 1);
    assert_eq!(response["replayed"], true);
    assert!(!String::from_utf8_lossy(&retry.stdout).contains(SECRET));

    let captured = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw both attempts")
        .unwrap();
    assert_eq!(captured.len(), 2);
    for request in &captured {
        assert_eq!(request.line, "POST /api/orchestration/works HTTP/1.1");
        assert_eq!(request.body, retained_bytes);
        assert!(signature_is_valid(
            &request.authorization,
            "POST",
            "/api/orchestration/works",
            &request.body
        ));
    }
    assert_ne!(
        auth_nonce(&captured[0].authorization),
        auth_nonce(&captured[1].authorization)
    );
}

fn auth_nonce(authorization: &str) -> &str {
    authorization
        .strip_prefix("HMAC-SHA256 ")
        .and_then(|value| value.split('.').nth(1))
        .expect("signed request has timestamp, nonce and signature")
}
