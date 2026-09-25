#[path = "support/orchestration_http.rs"]
mod http;

use http::{
    read_request, run_cli, signature_is_valid, write_cli_config, write_json, CapturedRequest,
};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
};

const WORK_ID: &str = "work_11111111-1111-4111-8111-111111111111";
const ARTIFACT_ID: &str = "22222222-2222-4222-8222-222222222222";

async fn write_json_status(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    value: &Value,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(value).unwrap();
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.shutdown().await
}

fn assert_signed_artifact_get(request: &CapturedRequest, work_id: &str, artifact_id: &str) {
    let route = format!("/api/orchestration/works/{work_id}/artifacts/{artifact_id}");
    assert_eq!(request.line, format!("GET {route} HTTP/1.1"));
    assert!(request.body.is_empty());
    assert!(signature_is_valid(
        &request.authorization,
        "GET",
        &route,
        &request.body
    ));
}

#[tokio::test]
async fn artifact_diff_decodes_binary_bytes_and_signs_the_artifact_get() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let diff = b"diff --git a/image.bin b/image.bin\nGIT binary patch\n\0\xff\x80";
    let encoded = hex::encode(diff);
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_request(&mut stream).await.unwrap();
        write_json(
            &mut stream,
            &json!({"artifactId": ARTIFACT_ID, "diffHex": encoded}),
        )
        .await
        .unwrap();
        request
    });

    let result = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "artifact",
            WORK_ID,
            ARTIFACT_ID,
            "--diff",
        ],
    )
    .await;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, diff);
    let request = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw artifact read")
        .unwrap();
    assert_signed_artifact_get(&request, WORK_ID, ARTIFACT_ID);
}

#[tokio::test]
async fn missing_corrupt_and_foreign_artifacts_fail_without_success_output() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for index in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            requests.push(read_request(&mut stream).await.unwrap());
            match index {
                0 => write_json(&mut stream, &json!({"artifactId": ARTIFACT_ID})).await,
                1 => {
                    write_json(
                        &mut stream,
                        &json!({"artifactId": ARTIFACT_ID, "diffHex": "not-hex"}),
                    )
                    .await
                }
                _ => {
                    write_json_status(
                        &mut stream,
                        404,
                        "Not Found",
                        &json!({"error": "artifact_not_found"}),
                    )
                    .await
                }
            }
            .unwrap();
        }
        requests
    });

    for expected_error in [
        "Candidate diff is missing",
        "Candidate diff is corrupt",
        "Server error 404",
    ] {
        let result = run_cli(
            home.path(),
            &[
                "orchestration",
                "work",
                "artifact",
                WORK_ID,
                ARTIFACT_ID,
                "--diff",
            ],
        )
        .await;
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected_error),
            "expected {expected_error:?}, stderr was {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    let requests = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw all artifact failure cases")
        .unwrap();
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_signed_artifact_get(request, WORK_ID, ARTIFACT_ID);
    }
}

#[tokio::test]
async fn traversal_work_id_is_rejected_before_network_access() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let server = tokio::spawn(async move {
        match tokio::time::timeout(Duration::from_secs(1), listener.accept()).await {
            Err(_) => false,
            Ok(Ok((mut stream, _))) => {
                let _ = read_request(&mut stream).await;
                let _ = write_json(&mut stream, &json!({})).await;
                true
            }
            Ok(Err(_)) => true,
        }
    });

    let result = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "artifact",
            "../outside",
            ARTIFACT_ID,
            "--diff",
        ],
    )
    .await;
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Invalid workId"));
    assert!(
        !server.await.unwrap(),
        "invalid work ID reached the mock server"
    );
}
