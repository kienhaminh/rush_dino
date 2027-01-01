mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, tool_chunk};
use rushdino_agent::provider::types::{ChatChunk, Usage};
use serde_json::json;

fn usage_chunk(text: &str, prompt: u32, completion: u32, cache_read: u32) -> ChatChunk {
    ChatChunk {
        delta: text.into(),
        usage: Some(Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: prompt + completion,
            cache_read_tokens: Some(cache_read),
            cache_write_tokens: Some(prompt.saturating_sub(cache_read)),
            context_tokens: Some(prompt + completion),
        }),
        finish_reason: Some("stop".into()),
        ..ChatChunk::end()
    }
}

#[tokio::test]
async fn chat_turn_with_tools_populates_traces_and_metrics_endpoints() {
    let model = MockModel::new(vec![
        tool_chunk(
            "call_write",
            "write_file",
            json!({ "path": "hello.txt", "content": "hi" }),
        ),
        usage_chunk("Wrote hello.txt", 1000, 60, 750),
    ]);
    let (app, _state, _tmp) = test_app(Some(model)).await;

    let (status, chat) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Create hello.txt" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chat["content"], "Wrote hello.txt");

    // GET /api/traces returns the completed turn root filtered by conversationId and botId.
    let (status, list) = send_json(
        &app,
        signed_request(
            Method::GET,
            "/api/traces?conversationId=desktop&botId=main&limit=20&offset=0",
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["total"], 1);
    let root = &list["items"][0];
    assert_eq!(root["kind"], "turn");
    assert_eq!(root["botId"], "main");
    assert_eq!(root["status"], "ok");
    assert_eq!(root["spanCount"], 4); // root + 2 llm_calls + 1 tool_call
    let trace_id = root["traceId"].as_str().unwrap();

    // GET /api/traces/:id returns the full span tree with token and cache telemetry.
    let (status, detail) = send_json(
        &app,
        signed_request(Method::GET, &format!("/api/traces/{trace_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["traceId"], trace_id);
    let spans = detail["spans"].as_array().unwrap();
    assert_eq!(spans.len(), 4);
    assert!(
        spans
            .iter()
            .any(|s| s["kind"] == "tool_call" && s["name"] == "write_file")
    );
    assert!(
        spans
            .iter()
            .any(|s| s["kind"] == "llm_call" && s["cacheReadTokens"] == 750)
    );

    // Unknown trace ID returns 404.
    let (status, _) = send_json(
        &app,
        signed_request(Method::GET, "/api/traces/does-not-exist", None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // GET /api/metrics returns aggregated token usage, cache hit rate, and bot/model breakdowns.
    let (status, metrics) = send_json(
        &app,
        signed_request(Method::GET, "/api/metrics?botId=main", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(metrics["llmCalls"], 2);
    assert_eq!(metrics["toolCalls"], 1);
    assert_eq!(metrics["toolErrors"], 0);
    assert_eq!(metrics["promptTokens"], 1000);
    assert_eq!(metrics["completionTokens"], 60);
    assert_eq!(metrics["cacheReadTokens"], 750);
    assert_eq!(metrics["cacheWriteTokens"], 250);
    assert!((metrics["cacheHitRate"].as_f64().unwrap() - 0.75).abs() < 1e-6);
    assert_eq!(metrics["byBot"].as_array().unwrap().len(), 1);
    assert_eq!(metrics["byBot"][0]["botId"], "main");
}
