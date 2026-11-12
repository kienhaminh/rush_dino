//! Team agents read Memory themselves with labelled sources (ADR 0046, #320). A teammate's
//! `memory` tool answers from global Memory and does not route through Main or the user.
//!
//! Failure scenarios this E2E guards:
//! - a teammate's search returns no labelled file hit when the answer lives in MEMORY.md;
//! - the response omits the precedence contract that explains Project vs global scope.
//!
//! Writes `$CARGO_TARGET_TMPDIR/memory_teammate.json`.
use reqwest::Method;
use reqwest::StatusCode;
use serde_json::json;

use crate::support::{
    caller_token,
    mock_provider::{setup_with_state, Mock},
    server::write_artifact,
};
use rushdino_agent::caller::Caller;
use rushdino_agent::recall::memory::PRECEDENCE_ACROSS;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_teammate_memory_search_returns_labelled_sources() {
    let home = tempfile::tempdir().expect("home");
    let mock = Mock::new("idle.".into());
    let (api, state) = setup_with_state(home.path(), mock).await;
    std::fs::write(
        home.path().join("MEMORY.md"),
        "# Preferences\nThe user drinks oolong tea.\n",
    )
    .expect("memory");
    let token = caller_token(
        &state,
        Caller {
            actor: "cli-probe".into(),
            conversation: Some("desktop".into()),
            ..Default::default()
        },
    );
    let (status, parsed) = api
        .call_as(
            token.secret(),
            Method::POST,
            "/api/agent-tools/memory",
            json!({"args": {"query": "oolong", "layer": "global"}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{parsed}");
    assert_eq!(
        parsed["global"]["files"][0]["path"], "MEMORY.md",
        "{parsed}"
    );
    assert!(
        parsed["global"]["files"][0]["snippet"]
            .as_str()
            .is_some_and(|snippet| snippet.contains("The user drinks oolong tea.")),
        "{parsed}"
    );
    assert!(
        parsed.get("precedence").is_none(),
        "global-only search: {parsed}"
    );
    let (status, all) = api
        .call_as(
            token.secret(),
            Method::POST,
            "/api/agent-tools/memory",
            json!({"args": {"query": "oolong", "layer": "all"}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(all["precedence"], PRECEDENCE_ACROSS, "{all}");
    assert!(all["projects"].is_array(), "labelled Project layers: {all}");
    assert_eq!(all["global"], parsed["global"], "{all}");
    write_artifact(
        "memory_teammate.json",
        &json!({"globalOnly": parsed, "allLayers": all}),
    );
}
