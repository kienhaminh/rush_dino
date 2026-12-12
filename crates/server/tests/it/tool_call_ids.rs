//! Tool call ids from an OpenAI-compatible provider that repeat or are missing.
//!
//! - Turns whose calls all carry `call_0`, and a turn whose call has no id,
//!   complete; every stored tool message has its own id, which keeps the
//!   provider's id as its prefix.
//! - Each tool result reaches the model under the id of the call it answers.
//!
//! Failure modes this guards:
//! - a repeated provider id collides with an earlier stored tool message and
//!   ends the turn with `UNIQUE constraint failed: messages.id`;
//! - a call without an id is stored under its stream index and collides the same way;
//! - the new id is given to the call but not to its result, so the provider
//!   gets a tool message for an unknown call.
//!
//! Writes `tool_call_ids.json` to `$CARGO_TARGET_TMPDIR`.
use serde_json::{json, Value};

use crate::support::{
    server::{open_db, write_artifact},
    tool_llm::ToolHarness,
};

#[tokio::test]
async fn repeated_and_missing_provider_ids_get_unique_stored_ids() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    *h.llm.call_id.lock().unwrap() = Some("call_0".to_owned());
    for query in ["first", "second"] {
        h.tool(
            "desktop",
            "bash",
            json!({"command": format!("printf {query}")}),
        )
        .await;
    }
    *h.llm.call_id.lock().unwrap() = Some(String::new());
    h.tool("desktop", "bash", json!({"command": "printf third"}))
        .await;

    let requests = h.requests.lock().unwrap().clone();
    let last = requests.last().expect("final request")["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let call_ids: Vec<Value> = last
        .iter()
        .filter(|m| m["role"] == "assistant")
        .filter_map(|m| m["tool_calls"].as_array().cloned())
        .flatten()
        .map(|call| call["id"].clone())
        .collect();
    let result_ids: Vec<Value> = last
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["tool_call_id"].clone())
        .collect();
    assert_eq!(call_ids.len(), 3, "{last:?}");
    assert_eq!(call_ids, result_ids, "each result answers its own call");
    let ids: Vec<&str> = call_ids.iter().filter_map(Value::as_str).collect();
    assert!(
        ids[..2].iter().all(|id| id.starts_with("call_0_")) && ids[0] != ids[1],
        "{ids:?}"
    );
    assert!(
        !ids[2].is_empty() && !ids[2].starts_with("call_0"),
        "{ids:?}"
    );

    let pool = open_db(home.path()).await;
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT id FROM messages WHERE role = 'tool' ORDER BY created_at")
            .fetch_all(&pool)
            .await
            .expect("tool messages");
    let mut distinct = stored.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(stored.len(), 3, "{stored:?}");
    assert_eq!(distinct.len(), 3, "{stored:?}");

    write_artifact(
        "tool_call_ids.json",
        &json!({"callIds": call_ids, "storedToolMessageIds": stored}),
    );
}
