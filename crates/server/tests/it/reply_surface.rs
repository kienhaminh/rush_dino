//! Main runs tell the model where the reply is read: a wide chat for the Mac
//! app and web. The hint is fixed per conversation, so the system prefix
//! is byte-identical turn to turn.

use rushdino_agent::reply_surface::WIDE_CHAT_HINT;
use serde_json::{json, Value};

use crate::support::{
    server::write_artifact,
    tool_llm::{strip_sent_header, ToolHarness},
};

/// Runs one turn and returns the system context the provider received.
async fn turn(h: &ToolHarness, conversation_id: &str, message: &str) -> String {
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"conversationId": conversation_id, "message": message}),
        )
        .await;
    let run_id = run["id"]
        .as_str()
        .unwrap_or_else(|| panic!("run id: {run}"));
    let done = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let request = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|m| {
                    m["role"] == "user"
                        && m["content"]
                            .as_str()
                            .is_some_and(|c| strip_sent_header(c) == message)
                })
            })
        })
        .cloned()
        .unwrap_or_else(|| panic!("no provider request for {message:?}"));
    request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .filter(|m| m["role"] == "system" || m["role"] == "developer")
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_runs_shape_replies_for_the_surface_they_land_on() {
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let desktop = turn(&h, "desktop", "how did p95 latency move this week").await;
    assert_eq!(desktop.matches(WIDE_CHAT_HINT).count(), 1);
    for action in ["default_space", "save_result"] {
        assert!(
            !desktop.contains(action),
            "tool details leaked into the prompt"
        );
    }
    let desktop_again = turn(&h, "desktop", "and the week before").await;
    assert_eq!(desktop_again, desktop, "desktop system prefix changed");

    let chat = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let session = turn(&h, chat["id"].as_str().unwrap(), "compare both weeks").await;
    assert!(session.contains(WIDE_CHAT_HINT), "{session}");

    let artifact: Value = json!({ "desktop": desktop });
    write_artifact("reply_surface_prompts.json", &artifact);
    h.stop().await;
}
