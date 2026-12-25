//! Exporting chats as JSON Lines through the production router after a real tool turn:
//! one line per conversation, with the turn's messages, run and recorded tool call, and the
//! bot and time filters. Writes `chat_export.json` to `$CARGO_TARGET_TMPDIR`.
use reqwest::StatusCode;
use serde_json::{json, Value};

use crate::support::{
    server::{wait_until, write_artifact},
    tool_llm::ToolHarness,
};

async fn export(h: &ToolHarness, query: &str) -> (usize, Vec<Value>) {
    let response = h
        .api
        .get_raw(&format!("/api/conversations/export{query}"))
        .await;
    assert_eq!(response.status(), StatusCode::OK, "{query}");
    assert_eq!(
        response.headers()["content-type"],
        "application/x-ndjson; charset=utf-8"
    );
    let count = response.headers()["x-rushdino-chats"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let body = response.text().await.unwrap();
    let lines = body
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
        .collect();
    (count, lines)
}

#[tokio::test]
async fn an_export_holds_the_turn_its_tool_call_and_its_run() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Read it.".into());
    let file = home.path().join("note.md");
    std::fs::write(&file, "ghi chú để đánh giá\n").unwrap();
    let read = h.tool("desktop", "read", json!({"path": file})).await;
    assert!(read.contains("ghi chú"), "{read}");
    wait_until("the read call's metric", || async {
        sqlx::query_scalar::<_, String>(
            "SELECT status FROM tool_invocations WHERE tool_name = 'read'",
        )
        .fetch_optional(h.state.pool().as_ref())
        .await
        .unwrap()
    })
    .await;

    let (count, lines) = export(&h, "").await;
    assert_eq!(count, lines.len());
    let chat = lines
        .iter()
        .find(|line| line["conversation"]["id"] == "desktop")
        .expect("the desktop chat");
    let main = h.api.get("/api/bots/main").await["id"].clone();
    assert_eq!(chat["bot"]["id"], main);
    let messages = chat["messages"].as_array().unwrap();
    let call = messages
        .iter()
        .find_map(|message| message["toolCalls"].as_array()?.first().cloned())
        .expect("the assistant's tool call");
    assert_eq!(call["name"], "read");
    let result = messages
        .iter()
        .find(|message| message["toolCallId"] == call["id"])
        .expect("the tool result");
    assert!(
        result["content"].as_str().unwrap().contains("ghi chú"),
        "{result}"
    );
    assert_eq!(chat["runs"][0]["state"], "completed", "{chat}");
    assert!(chat["runs"][0]["events"]
        .as_array()
        .is_some_and(|e| !e.is_empty()));
    let recorded = &chat["toolCalls"][0];
    assert_eq!(recorded["toolCallId"], call["id"]);
    assert_eq!(recorded["tool"], "read");
    assert!(recorded["judge"]["status"].is_string(), "{recorded}");
    write_artifact("chat_export.json", chat);

    let (count, lines) = export(&h, "?bot=main").await;
    assert_eq!(count, lines.len());
    assert!(
        lines.iter().all(|line| line["bot"]["id"] == main),
        "{lines:?}"
    );
    assert!(lines
        .iter()
        .any(|line| line["conversation"]["id"] == "desktop"));
    let (count, lines) = export(&h, "?since=2999-01-01T00:00:00Z").await;
    assert_eq!((count, lines.len()), (0, 0));

    let (status, error) = h
        .api
        .call(
            reqwest::Method::GET,
            "/api/conversations/export?since=yesterday",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    h.stop().await;
}
