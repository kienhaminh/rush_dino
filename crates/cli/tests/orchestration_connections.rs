#[path = "support/orchestration_http.rs"]
mod http;

use http::{read_request, run_cli, signature_is_valid, write_cli_config, write_json, SECRET};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::net::TcpListener;

#[tokio::test]
async fn connection_listing_supports_work_scope_and_setup_scope() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let server = tokio::spawn(async move {
        let mut captured = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            captured.push(read_request(&mut stream).await.unwrap());
            write_json(
                &mut stream,
                &json!({
                    "schemaVersion": 1,
                    "items": [{
                        "connectionId": "fake",
                        "contextFingerprint": "a".repeat(64),
                        "readiness": "blocked",
                        "reasons": ["No fixture executable is configured"]
                    }]
                }),
            )
            .await
            .unwrap();
        }
        captured
    });

    let work_id = format!("work_{}", uuid::Uuid::new_v4());
    let scoped = run_cli(
        home.path(),
        &[
            "orchestration",
            "connections",
            "--task",
            "code",
            "--work-id",
            &work_id,
        ],
    )
    .await;
    assert!(
        scoped.status.success(),
        "{}",
        String::from_utf8_lossy(&scoped.stderr)
    );
    let rendered: Value = serde_json::from_slice(&scoped.stdout).unwrap();
    assert_eq!(
        rendered["items"][0]["contextFingerprint"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(rendered["items"][0]["readiness"], "blocked");

    let setup = run_cli(home.path(), &["orchestration", "connections"]).await;
    assert!(
        setup.status.success(),
        "{}",
        String::from_utf8_lossy(&setup.stderr)
    );
    assert!(!String::from_utf8_lossy(&setup.stdout).contains(SECRET));

    let captured = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw scoped and setup requests")
        .unwrap();
    assert_eq!(
        captured[0].line,
        format!("GET /api/orchestration/connections?task=code&workId={work_id} HTTP/1.1")
    );
    assert_eq!(
        captured[1].line,
        "GET /api/orchestration/connections HTTP/1.1"
    );
    for request in &captured {
        assert!(signature_is_valid(
            &request.authorization,
            "GET",
            "/api/orchestration/connections",
            &[]
        ));
    }
}

#[tokio::test]
async fn probe_retry_keeps_route_body_and_command_id_with_fresh_nonce() {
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
            write_json(
                &mut stream,
                &json!({
                    "schemaVersion": 1,
                    "receipt": {"receiptId": "probe-receipt-1", "commandId": command["commandId"]},
                    "workId": command["workId"],
                    "invocationId": "invocation-1",
                    "connectionId": "fake",
                    "readiness": "blocked",
                    "replayed": true
                }),
            )
            .await
            .unwrap();
        }
        captured
    });

    let work_id = format!("work_{}", uuid::Uuid::new_v4());
    let fingerprint = "b".repeat(64);
    let envelope = home.path().join("inflight").join("probe.json");
    let envelope_string = envelope.to_str().unwrap();
    let first = run_cli(
        home.path(),
        &[
            "orchestration",
            "probe",
            "fake",
            "--work-id",
            &work_id,
            "--expected-work-version",
            "4",
            "--context-fingerprint",
            &fingerprint,
            "--task",
            "code",
            "--class",
            "tool",
            "--requested-model",
            "fixture-model",
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(!first.status.success());
    let stderr = String::from_utf8_lossy(&first.stderr);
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
    assert_eq!(retained["envelopeVersion"], 1);
    assert_eq!(retained["target"]["kind"], "probe");
    assert_eq!(retained["target"]["connectionId"], "fake");
    let body_bytes = retained["body"].as_str().unwrap().as_bytes().to_vec();
    let body: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body["schemaVersion"], 1);
    assert_eq!(body["workId"], work_id);
    assert_eq!(body["expectedWorkVersion"], 4);
    assert_eq!(body["expectedRevisionId"], Value::Null);
    assert_eq!(body["contextFingerprint"], fingerprint);
    assert_eq!(body["task"], "code");
    assert_eq!(body["class"], "tool");
    assert_eq!(body["requestedModel"], "fixture-model");
    assert!(body["commandId"]
        .as_str()
        .unwrap()
        .parse::<uuid::Uuid>()
        .is_ok());

    let retry = run_cli(
        home.path(),
        &[
            "orchestration",
            "probe-retry",
            "fake",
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
    let receipt: Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(receipt["receipt"]["receiptId"], "probe-receipt-1");
    assert_eq!(receipt["receipt"]["commandId"], body["commandId"]);
    assert_eq!(receipt["invocationId"], "invocation-1");
    assert!(!String::from_utf8_lossy(&retry.stdout).contains(SECRET));

    // The connection ID is part of the retained target and cannot be changed at retry.
    let changed_target = run_cli(
        home.path(),
        &[
            "orchestration",
            "probe-retry",
            "other",
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(!changed_target.status.success());
    assert!(String::from_utf8_lossy(&changed_target.stderr).contains("different target"));

    let captured = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw original probe and replay")
        .unwrap();
    assert_eq!(captured.len(), 2);
    for request in &captured {
        assert_eq!(
            request.line,
            "POST /api/orchestration/connections/fake/probes HTTP/1.1"
        );
        assert_eq!(request.body, body_bytes);
        assert!(signature_is_valid(
            &request.authorization,
            "POST",
            "/api/orchestration/connections/fake/probes",
            &request.body
        ));
    }
    assert_ne!(
        auth_nonce(&captured[0].authorization),
        auth_nonce(&captured[1].authorization)
    );
}

#[tokio::test]
async fn probe_rejects_unsafe_targets_invalid_tasks_and_bad_context_before_persisting() {
    let home = tempfile::tempdir().unwrap();
    let envelope = home.path().join("probe.json");
    let envelope_string = envelope.to_str().unwrap();
    let fingerprint = "c".repeat(64);
    let work_id = format!("work_{}", uuid::Uuid::new_v4());

    for args in [
        vec![
            "orchestration",
            "probe",
            "../other",
            "--context-fingerprint",
            fingerprint.as_str(),
            "--task",
            "code",
            "--class",
            "tool",
            "--envelope",
            envelope_string,
        ],
        vec![
            "orchestration",
            "probe",
            "fake",
            "--context-fingerprint",
            "not-a-sha256",
            "--task",
            "code",
            "--class",
            "tool",
            "--envelope",
            envelope_string,
        ],
        vec![
            "orchestration",
            "probe",
            "fake",
            "--context-fingerprint",
            fingerprint.as_str(),
            "--task",
            "untrusted-task",
            "--class",
            "tool",
            "--envelope",
            envelope_string,
        ],
        vec![
            "orchestration",
            "probe",
            "fake",
            "--work-id",
            work_id.as_str(),
            "--context-fingerprint",
            fingerprint.as_str(),
            "--task",
            "code",
            "--class",
            "tool",
            "--envelope",
            envelope_string,
        ],
    ] {
        let output = run_cli(home.path(), &args).await;
        assert!(!output.status.success());
        assert!(!envelope.exists());
    }
}

#[tokio::test]
async fn setup_probe_omits_work_scope_and_defaults_version_to_zero() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_request(&mut stream).await.unwrap();
        write_json(
            &mut stream,
            &json!({"schemaVersion": 1, "receipt": {"receiptId": "setup-probe"}}),
        )
        .await
        .unwrap();
        request
    });

    let envelope = home.path().join("inflight").join("setup-probe.json");
    let output = run_cli(
        home.path(),
        &[
            "orchestration",
            "probe",
            "fake",
            "--context-fingerprint",
            &"d".repeat(64),
            "--task",
            "planner",
            "--class",
            "metadata",
            "--envelope",
            envelope.to_str().unwrap(),
        ],
    )
    .await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let retained: Value = serde_json::from_slice(&std::fs::read(&envelope).unwrap()).unwrap();
    let body: Value = serde_json::from_str(retained["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["workId"], Value::Null);
    assert_eq!(body["expectedWorkVersion"], 0);
    assert_eq!(body["expectedRevisionId"], Value::Null);
    assert_eq!(body["task"], "planner");
    assert_eq!(body["class"], "metadata");

    let request = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw setup probe")
        .unwrap();
    assert_eq!(
        request.line,
        "POST /api/orchestration/connections/fake/probes HTTP/1.1"
    );
    assert!(signature_is_valid(
        &request.authorization,
        "POST",
        "/api/orchestration/connections/fake/probes",
        &request.body
    ));
    assert_eq!(request.body, retained["body"].as_str().unwrap().as_bytes());
}

#[tokio::test]
async fn resume_retains_command_and_retries_same_work_route() {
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
                drop(stream);
                continue;
            }
            let command: Value = serde_json::from_slice(&captured[0].body).unwrap();
            write_json(
                &mut stream,
                &json!({
                    "schemaVersion": 1,
                    "receipt": {"receiptId": "resume-receipt-1", "commandId": command["commandId"]},
                    "workId": "work-fixture",
                    "replayed": true
                }),
            )
            .await
            .unwrap();
        }
        captured
    });

    let work_id = format!("work_{}", uuid::Uuid::new_v4());
    let envelope = home.path().join("inflight").join("resume.json");
    let envelope_string = envelope.to_str().unwrap();
    let first = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "resume",
            &work_id,
            "--expected-work-version",
            "9",
            "--connection-id",
            "fake",
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(!first.status.success());
    assert!(envelope.is_file());
    let retained: Value = serde_json::from_slice(&std::fs::read(&envelope).unwrap()).unwrap();
    assert_eq!(retained["envelopeVersion"], 1);
    assert_eq!(retained["target"]["kind"], "resume");
    assert_eq!(retained["target"]["workId"], work_id);
    let body_bytes = retained["body"].as_str().unwrap().as_bytes().to_vec();
    let body: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body["schemaVersion"], 1);
    assert_eq!(body["operation"], "resume");
    assert_eq!(body["expectedWorkVersion"], 9);
    assert_eq!(body["expectedRevisionId"], Value::Null);
    assert_eq!(body["payload"]["preferredConnectionId"], "fake");
    assert_eq!(body["payload"]["task"], "planner");
    assert!(body["commandId"]
        .as_str()
        .unwrap()
        .parse::<uuid::Uuid>()
        .is_ok());

    let retry = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "resume-retry",
            &work_id,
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
    let receipt: Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(receipt["receipt"]["receiptId"], "resume-receipt-1");
    assert_eq!(receipt["receipt"]["commandId"], body["commandId"]);

    let changed_target = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "resume-retry",
            &format!("work_{}", uuid::Uuid::new_v4()),
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(!changed_target.status.success());

    let captured = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw resume and replay")
        .unwrap();
    assert_eq!(captured.len(), 2);
    for request in &captured {
        assert_eq!(
            request.line,
            format!("POST /api/orchestration/works/{work_id}/commands HTTP/1.1")
        );
        assert_eq!(request.body, body_bytes);
        assert!(signature_is_valid(
            &request.authorization,
            "POST",
            &format!("/api/orchestration/works/{work_id}/commands"),
            &request.body
        ));
    }
    assert_ne!(
        auth_nonce(&captured[0].authorization),
        auth_nonce(&captured[1].authorization)
    );
}

#[tokio::test]
async fn reconcile_retains_command_and_retries_same_work_route() {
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
                drop(stream);
                continue;
            }
            let command: Value = serde_json::from_slice(&captured[0].body).unwrap();
            write_json(
                &mut stream,
                &json!({
                    "schemaVersion": 1,
                    "receipt": {"receiptId": "reconcile-receipt-1", "commandId": command["commandId"]},
                    "workId": "work-fixture",
                    "replayed": true
                }),
            )
            .await
            .unwrap();
        }
        captured
    });

    let work_id = format!("work_{}", uuid::Uuid::new_v4());
    let envelope = home.path().join("inflight").join("reconcile.json");
    let envelope_string = envelope.to_str().unwrap();
    let first = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "reconcile",
            &work_id,
            "--expected-work-version",
            "9",
            "--expected-revision-id",
            "rev-fixture",
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(!first.status.success());
    assert!(envelope.is_file());
    let retained: Value = serde_json::from_slice(&std::fs::read(&envelope).unwrap()).unwrap();
    assert_eq!(retained["envelopeVersion"], 1);
    assert_eq!(retained["target"]["kind"], "reconcile");
    assert_eq!(retained["target"]["workId"], work_id);
    let body_bytes = retained["body"].as_str().unwrap().as_bytes().to_vec();
    let body: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body["schemaVersion"], 1);
    assert_eq!(body["operation"], "reconcile");
    assert_eq!(body["expectedWorkVersion"], 9);
    assert_eq!(body["expectedRevisionId"], "rev-fixture");
    assert_eq!(body["payload"], json!({}));
    assert!(body["commandId"]
        .as_str()
        .unwrap()
        .parse::<uuid::Uuid>()
        .is_ok());

    let retry = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "reconcile-retry",
            &work_id,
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
    let receipt: Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(receipt["receipt"]["receiptId"], "reconcile-receipt-1");
    assert_eq!(receipt["receipt"]["commandId"], body["commandId"]);

    let changed_target = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "reconcile-retry",
            &format!("work_{}", uuid::Uuid::new_v4()),
            "--envelope",
            envelope_string,
        ],
    )
    .await;
    assert!(!changed_target.status.success());

    let captured = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw reconcile and replay")
        .unwrap();
    assert_eq!(captured.len(), 2);
    for request in &captured {
        assert_eq!(
            request.line,
            format!("POST /api/orchestration/works/{work_id}/commands HTTP/1.1")
        );
        assert_eq!(request.body, body_bytes);
        assert!(signature_is_valid(
            &request.authorization,
            "POST",
            &format!("/api/orchestration/works/{work_id}/commands"),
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
