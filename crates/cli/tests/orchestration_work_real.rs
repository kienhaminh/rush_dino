#[path = "support/orchestration_server.rs"]
mod server_fixture;

use serde_json::Value;
use std::path::Path;
use tokio::process::Command;

#[tokio::test]
async fn cli_create_retry_and_queries_use_the_real_durable_api() {
    let home = tempfile::tempdir().unwrap();
    let _server = server_fixture::Server::start(home.path()).await;
    let envelope = home.path().join("work-create.json");
    let envelope_path = envelope.to_str().unwrap();
    let submit = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "submit",
            "--request",
            "Fix the offline fixture",
            "--objective",
            "Create an inspectable waiting Work",
            "--criteria",
            "Keep the request unchanged",
            "--workspace-profile-id",
            "fixture",
            "--base-ref",
            "dev",
            "--scope-profile-id",
            "local",
            "--budget-profile-id",
            "small",
            "--envelope",
            envelope_path,
        ],
    )
    .await;
    assert!(
        submit.status.success(),
        "{}",
        String::from_utf8_lossy(&submit.stderr)
    );
    let admitted: Value = serde_json::from_slice(&submit.stdout).unwrap();
    assert_eq!(admitted["schemaVersion"], 1);
    assert_eq!(admitted["replayed"], false);
    assert_eq!(admitted["workVersion"], 1);
    assert_eq!(admitted["eventCursor"], 1);
    assert_eq!(admitted["runId"], Value::Null);
    assert_eq!(admitted["revisionId"], Value::Null);
    assert_eq!(
        admitted["workId"],
        serde_json::from_slice::<Value>(&std::fs::read(&envelope).unwrap()).unwrap()["workId"]
    );
    let work_id = admitted["workId"].as_str().unwrap();
    let command_id = admitted["receipt"]["commandId"].as_str().unwrap();

    let snapshot = run_cli(home.path(), &["orchestration", "work", "status", work_id]).await;
    assert!(
        snapshot.status.success(),
        "{}",
        String::from_utf8_lossy(&snapshot.stderr)
    );
    let snapshot: Value = serde_json::from_slice(&snapshot.stdout).unwrap();
    assert_eq!(snapshot["workId"], work_id);
    assert_eq!(snapshot["state"], "waiting_for_connection");
    assert_eq!(snapshot["reason"], "connection_not_probed");

    let events = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "events",
            work_id,
            "--after",
            "0",
            "--limit",
            "10",
        ],
    )
    .await;
    assert!(
        events.status.success(),
        "{}",
        String::from_utf8_lossy(&events.stderr)
    );
    let events: Value = serde_json::from_slice(&events.stdout).unwrap();
    assert_eq!(events["items"].as_array().unwrap().len(), 1);
    assert_eq!(events["nextCursor"], 1);

    let receipt = run_cli(
        home.path(),
        &["orchestration", "work", "receipt", work_id, command_id],
    )
    .await;
    assert!(
        receipt.status.success(),
        "{}",
        String::from_utf8_lossy(&receipt.stderr)
    );
    let receipt: Value = serde_json::from_slice(&receipt.stdout).unwrap();
    assert_eq!(receipt["receipt"], admitted["receipt"]);

    let retry = run_cli(
        home.path(),
        &[
            "orchestration",
            "work",
            "retry",
            "--envelope",
            envelope_path,
        ],
    )
    .await;
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let retry: Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(retry["replayed"], true);
    assert_eq!(retry["workId"], admitted["workId"]);
    assert_eq!(retry["receipt"], admitted["receipt"]);
}

async fn run_cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .args(args)
        .env_clear()
        .env("RUSHDINO_HOME", home)
        .env("HOME", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .output()
        .await
        .unwrap()
}
