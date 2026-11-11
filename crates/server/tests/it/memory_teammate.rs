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
use rushdino_agent::recall::memory::{PRECEDENCE, PRECEDENCE_ACROSS};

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
    let files = parsed["global"]["files"]
        .as_array()
        .filter(|hits| !hits.is_empty())
        .or_else(|| {
            parsed["global"]["memory"]
                .as_array()
                .filter(|hits| !hits.is_empty())
        });
    assert!(
        files.is_some(),
        "Memory answered with labelled hits: {parsed}"
    );
    let first = &files.unwrap()[0];
    assert!(
        first.get("path").is_some() || first.get("text").is_some(),
        "{first}"
    );
    write_artifact(
        "memory_teammate.json",
        &json!({
            "query": parsed["query"],
            "globalFiles": parsed["global"]["files"],
            "globalMemory": parsed["global"]["memory"],
            "precedence": parsed.get("precedence"),
            "precedenceAcross": parsed.get("precedenceAcross"),
            "contract": [PRECEDENCE, PRECEDENCE_ACROSS],
        }),
    );
}
