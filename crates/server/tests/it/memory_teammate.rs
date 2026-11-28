//! Team agents read Memory themselves with labelled sources (ADR 0046, #320). A teammate's
//! `memory` tool answers from global Memory and does not route through Main or the user.
//!
//! Failure scenarios this E2E guards:
//! - a teammate's search returns no labelled file hit when the answer lives in MEMORY.md;
//! - the response keeps a layer split now that Memory has one install-wide scope.
//!
//! Writes `$CARGO_TARGET_TMPDIR/memory_teammate.json`.
use rushdino_agent::runtime_context::{with_tool_execution_context, ToolExecutionContext};
use serde_json::{json, Value};

use crate::support::{
    mock_provider::{setup_with_state, Mock},
    server::write_artifact,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_teammate_memory_search_returns_labelled_sources() {
    let home = tempfile::tempdir().expect("home");
    let mock = Mock::new("idle.".into());
    let (_api, state) = setup_with_state(home.path(), mock).await;
    std::fs::write(
        home.path().join("MEMORY.md"),
        "# Preferences\nThe user drinks oolong tea.\n",
    )
    .expect("memory");
    let engine = state.engine().expect("engine");
    let registry = engine.tool_registry();
    let tool = registry.get("memory").expect("memory tool");
    let raw = with_tool_execution_context(
        ToolExecutionContext {
            actor_id: "cli-probe".into(),
            conversation_id: Some("desktop".into()),
            ..Default::default()
        },
        tool.execute(json!({"action": "search_memory", "query": "oolong"})),
    )
    .await
    .expect("memory search");
    let parsed: Value = serde_json::from_str(&raw).expect("json");
    assert_eq!(parsed["files"][0]["path"], "MEMORY.md", "{parsed}");
    assert!(
        parsed["files"][0]["snippet"]
            .as_str()
            .is_some_and(|snippet| snippet.contains("The user drinks oolong tea.")),
        "{parsed}"
    );
    assert!(
        parsed.get("global").is_none() && parsed.get("projects").is_none(),
        "one install-wide scope, no layers: {parsed}"
    );
    write_artifact("memory_teammate.json", &json!({"search": parsed}));
}
