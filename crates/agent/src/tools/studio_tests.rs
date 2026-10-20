use serde_json::{json, Value};

use super::StudioTool;
use crate::{
    studios::StudioStore,
    tool_registry::Tool,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

async fn tool() -> (tempfile::TempDir, StudioTool) {
    let home = tempfile::tempdir().unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let tool = StudioTool::new(StudioStore::new(pool, home.path().to_path_buf()));
    (home, tool)
}

fn manifest(network: &[&str]) -> String {
    json!({
        "schema": 1,
        "name": "Music studio",
        "entry": "index.html",
        "permissions": {"network": network},
    })
    .to_string()
}

fn context(actor_id: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor_id.to_owned(),
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

async fn call(tool: &StudioTool, args: Value) -> Value {
    let output = with_tool_execution_context(context("main"), tool.execute(args))
        .await
        .unwrap();
    serde_json::from_str(&output).unwrap()
}

#[tokio::test]
async fn agent_builds_reads_and_rolls_back_a_studio() {
    let (_home, tool) = tool().await;
    let first = call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {
            "studio.json": manifest(&[]),
            "index.html": "<h1>v1</h1>",
        }}),
    )
    .await;
    assert_eq!(first["revision"]["status"], "ready");
    assert_eq!(first["revision"]["author"], "agent:main");
    assert!(first["note"].as_str().unwrap().contains("live"));

    let second = call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {"index.html": "<h1>v2</h1>"}}),
    )
    .await;
    assert_eq!(second["revision"]["revision"], 2);

    let listed = call(&tool, json!({"action": "list"})).await;
    assert_eq!(listed["studios"][0]["id"], "music");

    let got = call(&tool, json!({"action": "get", "studio": "music"})).await;
    assert_eq!(got["studio"]["activeRevision"], 2);
    assert_eq!(got["files"]["revision"], 2);
    assert_eq!(got["files"]["paths"], json!(["index.html", "studio.json"]));

    let read = call(
        &tool,
        json!({"action": "read", "studio": "music", "path": "index.html", "revision": 1}),
    )
    .await;
    assert_eq!(read["content"], "<h1>v1</h1>");

    let rolled_back = call(
        &tool,
        json!({"action": "rollback", "studio": "music", "revision": 1}),
    )
    .await;
    assert_eq!(rolled_back["revision"]["active"], true);
}

#[tokio::test]
async fn widened_permissions_tell_the_agent_to_ask_the_operator() {
    let (_home, tool) = tool().await;
    call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {
            "studio.json": manifest(&[]),
            "index.html": "x",
        }}),
    )
    .await;
    let widened = call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {
            "studio.json": manifest(&["cdn.jsdelivr.net"]),
        }}),
    )
    .await;
    assert_eq!(widened["revision"]["status"], "awaiting_approval");
    let note = widened["note"].as_str().unwrap();
    assert!(note.contains("approve"), "{note}");
    assert!(note.contains("cdn.jsdelivr.net"), "{note}");

    let read = call(
        &tool,
        json!({"action": "read", "studio": "music", "path": "studio.json"}),
    )
    .await;
    assert_eq!(read["revision"], 2, "the agent reads its pending revision");
}

#[tokio::test]
async fn operator_actions_and_bad_input_are_refused() {
    let (_home, tool) = tool().await;
    for (args, expected) in [
        (
            json!({"action": "decide", "studio": "music", "revision": 1}),
            "unknown action decide",
        ),
        (
            json!({"action": "delete", "studio": "music"}),
            "unknown action delete",
        ),
        (
            json!({"action": "publish", "studio": "music"}),
            "publish needs files or delete",
        ),
        (
            json!({"action": "read", "studio": "music"}),
            "path is required",
        ),
        (
            json!({"action": "publish", "studio": "music", "files": {"index.html": 3}}),
            "index.html must be text",
        ),
    ] {
        match tool.execute(args.clone()).await {
            Err(rushdino_common::AppError::Validation(message)) => {
                assert!(message.contains(expected), "{args}: {message}")
            }
            other => panic!("{args} should be refused, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn bridge_permissions_also_wait_for_the_operator() {
    let (_home, tool) = tool().await;
    call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {
            "studio.json": manifest(&[]),
            "index.html": "x",
        }}),
    )
    .await;
    let widened = call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {
            "studio.json": json!({
                "schema": 1,
                "name": "Music studio",
                "entry": "index.html",
                "permissions": {"storage": true, "agent": true, "projectFiles": "readwrite"},
                "actions": [{"name": "addTrack"}],
            }).to_string(),
        }}),
    )
    .await;
    assert_eq!(widened["revision"]["status"], "awaiting_approval");
    let note = widened["note"].as_str().unwrap();
    assert!(note.contains("storage"), "{note}");
    assert!(note.contains("agents"), "{note}");
    assert!(note.contains("reading and writing Project files"), "{note}");

    let actions_only = call(
        &tool,
        json!({"action": "publish", "studio": "music", "files": {
            "studio.json": json!({
                "schema": 1,
                "name": "Music studio",
                "entry": "index.html",
                "actions": [{"name": "addTrack"}],
            }).to_string(),
        }}),
    )
    .await;
    assert_eq!(
        actions_only["revision"]["status"], "ready",
        "declaring actions needs no approval"
    );
}
