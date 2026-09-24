#[path = "support/orchestration_http.rs"]
mod http;

use http::{read_request, run_cli, signature_is_valid, write_cli_config, write_json};
use serde_json::json;
use std::time::Duration;
use tokio::net::TcpListener;

const WORK_ID: &str = "work_11111111-1111-4111-8111-111111111111";
const COMMAND_ID: &str = "22222222-2222-4222-8222-222222222222";

#[tokio::test]
async fn work_reads_use_bounded_contract_routes() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    write_cli_config(home.path(), port);
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().await.unwrap();
            requests.push(read_request(&mut stream).await.unwrap());
            write_json(&mut stream, &json!({"ok": true})).await.unwrap();
        }
        requests
    });

    for args in [
        vec!["orchestration", "work", "status", WORK_ID],
        vec![
            "orchestration",
            "work",
            "events",
            WORK_ID,
            "--after",
            "12",
            "--limit",
            "25",
        ],
        vec!["orchestration", "work", "receipt", WORK_ID, COMMAND_ID],
    ] {
        let result = run_cli(home.path(), &args).await;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    let requests = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect("mock server saw all read requests")
        .unwrap();
    let paths = requests
        .iter()
        .map(|request| request.line.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        vec![
            format!("GET /api/orchestration/works/{WORK_ID} HTTP/1.1"),
            format!("GET /api/orchestration/works/{WORK_ID}/events?after=12&limit=25 HTTP/1.1"),
            format!("GET /api/orchestration/works/{WORK_ID}/commands/{COMMAND_ID} HTTP/1.1"),
        ]
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
    );
    for request in requests {
        assert!(request.body.is_empty());
        let mut request_line = request.line.split_whitespace();
        let method = request_line.next().unwrap();
        let uri = request_line.next().unwrap();
        let path = uri.split('?').next().unwrap();
        assert!(signature_is_valid(
            &request.authorization,
            method,
            path,
            &request.body
        ));
    }
}

#[tokio::test]
async fn submit_never_overwrites_existing_or_symlink_envelopes() {
    let home = tempfile::tempdir().unwrap();
    let submit_base = [
        "orchestration",
        "work",
        "submit",
        "--request",
        "fixture request",
        "--workspace-profile-id",
        "project",
        "--base-ref",
        "dev",
        "--scope-profile-id",
        "local",
        "--budget-profile-id",
        "small",
        "--envelope",
    ];
    let existing = home.path().join("existing.json");
    std::fs::write(&existing, b"keep this file").unwrap();
    let existing_string = existing.to_str().unwrap();
    let mut args = submit_base.to_vec();
    args.push(existing_string);
    let result = run_cli(home.path(), &args).await;
    assert!(!result.status.success());
    assert_eq!(std::fs::read(existing).unwrap(), b"keep this file");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = home.path().join("target.json");
        let link = home.path().join("link.json");
        std::fs::write(&target, b"keep the symlink target").unwrap();
        symlink(&target, &link).unwrap();
        let link_string = link.to_str().unwrap();
        let mut args = submit_base.to_vec();
        args.push(link_string);
        let result = run_cli(home.path(), &args).await;
        assert!(!result.status.success());
        assert_eq!(std::fs::read(target).unwrap(), b"keep the symlink target");
        assert!(link.is_symlink());

        let retry = run_cli(
            home.path(),
            &["orchestration", "work", "retry", "--envelope", link_string],
        )
        .await;
        assert!(!retry.status.success());
        assert!(String::from_utf8_lossy(&retry.stderr).contains("not a symlink"));
    }
}
