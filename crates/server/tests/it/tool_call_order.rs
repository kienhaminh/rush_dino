//! Tool calls from one response that write run alone, in the order the model
//! made them; calls that only read may run together.
//!
//! - Two `bash` edits on one file both land, and a `read` after them sees both.
//! - A `read` of a file an earlier `bash` write in the same response creates sees it.
//! - The calls keep the order the model streamed them in, and their results
//!   reach the model in that order, each under its call's id.
//!
//! Failure modes this guards:
//! - concurrent shell edits of one file read the same original, so the last write drops the other edit;
//! - a read starts before the write it follows, and misses the file or the edit;
//! - the provider stream parser reorders the calls before they run;
//! - results come back out of order or under the wrong `tool_call_id`.
//!
//! Writes `tool_call_order.json` to `$CARGO_TARGET_TMPDIR`.
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

fn results(tool_messages: &[Value]) -> Vec<Value> {
    tool_messages
        .iter()
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect()
}

fn assert_in_call_order(calls: &Value, names: &[&str], results: &[Value]) {
    let calls = calls.as_array().expect("tool calls");
    let called: Vec<&str> = calls
        .iter()
        .map(|call| call["function"]["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        called, names,
        "the calls keep the streamed order: {calls:?}"
    );
    let call_ids: Vec<&Value> = calls.iter().map(|call| &call["id"]).collect();
    let result_ids: Vec<&Value> = results.iter().map(|m| &m["tool_call_id"]).collect();
    assert_eq!(call_ids, result_ids, "{results:?}");
}

#[tokio::test]
async fn writes_in_one_response_run_in_call_order() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let written = h
        .tool(
            "desktop",
            "bash",
            json!({"command": "mkdir -p order && printf 'alpha\\nbeta\\n' > order/notes.md"}),
        )
        .await;
    assert!(!written.starts_with("[tool_error"), "{written}");

    let (edit_calls, edit_messages) = h
        .tools(
            "desktop",
            vec![
                (
                    "bash",
                    json!({"command": "sed 's/alpha/ALPHA/' order/notes.md > order/tmp && mv order/tmp order/notes.md"}),
                ),
                (
                    "bash",
                    json!({"command": "sed 's/beta/BETA/' order/notes.md > order/tmp && mv order/tmp order/notes.md"}),
                ),
                ("read", json!({"path": "order/notes.md"})),
            ],
        )
        .await;
    let edits = results(&edit_messages);
    assert_eq!(edits.len(), 3, "{edits:?}");
    assert_in_call_order(&edit_calls, &["bash", "bash", "read"], &edits);
    for edit in &edits[..2] {
        let content = edit["content"].as_str().unwrap_or_default();
        assert!(!content.starts_with("[tool_error"), "{content}");
    }
    let seen = edits[2]["content"].as_str().unwrap_or_default();
    assert!(
        seen.contains("ALPHA") && seen.contains("BETA"),
        "both edits land: {seen}"
    );

    let (create_calls, create_messages) = h
        .tools(
            "desktop",
            vec![
                (
                    "bash",
                    json!({"command": "printf 'freshly written' > order/fresh.md"}),
                ),
                ("read", json!({"path": "order/fresh.md"})),
            ],
        )
        .await;
    let created = results(&create_messages);
    assert_eq!(created.len(), 2, "{created:?}");
    assert_in_call_order(&create_calls, &["bash", "read"], &created);
    let seen_fresh = created[1]["content"].as_str().unwrap_or_default();
    assert!(seen_fresh.contains("freshly written"), "{seen_fresh}");

    write_artifact(
        "tool_call_order.json",
        &json!({
            "edits": {"calls": edit_calls, "results": edits},
            "writeThenRead": {"calls": create_calls, "results": created},
        }),
    );
}
