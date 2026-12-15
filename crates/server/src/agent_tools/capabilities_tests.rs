use rushdino_agent::tool_registry::Tool;
use serde_json::{json, Value};

use super::CapabilitiesTool;

#[tokio::test]
async fn capabilities_tool_routes_cli_work_to_client_without_server_discovery() {
    let tool = CapabilitiesTool;
    assert!(tool.concurrency_safe());
    assert_eq!(tool.parameters()["additionalProperties"], false);
    let out = tool.execute(json!({})).await.unwrap();
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert!(parsed["local_clis"].is_null());
    let guidance = parsed["guidance"].as_str().unwrap();
    assert!(guidance.contains("Dùng Codex CLI để"));
    assert!(guidance.contains("Check Codex CLI"));
    assert!(guidance.contains("does not authorize a run"));
    assert!(!guidance.contains("target=client"));
}
