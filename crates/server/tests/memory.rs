mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk};
use rushdino_agent::memory::{MemoryKind, NewMemory};
use serde_json::{Value, json};

#[tokio::test]
async fn lists_searches_deletes_memories_and_injects_active_rules_into_main_turn() {
    let model = MockModel::new(vec![text_chunk("Chào bạn!")]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    let shared = state
        .memory
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "Language",
            "Always reply in Vietnamese",
        ))
        .await
        .unwrap();
    let coder_only = state
        .memory
        .save(
            NewMemory::rule(MemoryKind::Strategy, "Coder tip", "Run clippy")
                .with_owner("coder")
                .with_author("main"),
        )
        .await
        .unwrap();

    // GET /api/memories lists active memories
    let (status, list) = send_json(&app, signed_request(Method::GET, "/api/memories", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 2);

    // Filter by owner
    let (status, coder_list) = send_json(
        &app,
        signed_request(Method::GET, "/api/memories?owner=coder", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let coder_items = coder_list["items"].as_array().unwrap();
    assert_eq!(coder_items.len(), 1);
    assert_eq!(coder_items[0]["id"], coder_only.id);

    // Search by query
    let (status, search_list) = send_json(
        &app,
        signed_request(Method::GET, "/api/memories?q=Vietnamese", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let hits = search_list["items"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["id"], shared.id);

    // Main chat turn injects shared rule (not coder-only rule) and exposes `memory` tool
    let (status, chat) = send_json(
        &app,
        signed_request(Method::POST, "/api/chat", Some(json!({ "message": "hi" }))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(chat["content"], "Chào bạn!");

    let recorded = model.recorded_requests();
    assert_eq!(recorded.len(), 1);
    let req = &recorded[0];
    assert!(
        req.tools
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|t| t.name == "memory")
    );
    let memory_msg = req
        .messages
        .iter()
        .find(|m| m.content.contains("[Long-term memory]"))
        .expect("main turn should receive injected memory block");
    assert!(memory_msg.content.contains("Always reply in Vietnamese"));
    assert!(!memory_msg.content.contains("Run clippy"));

    // DELETE /api/memories/:id archives the entry
    let (status, body) = send_json(
        &app,
        signed_request(
            Method::DELETE,
            &format!("/api/memories/{}", shared.id),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["archived"], Value::Bool(true));

    let (status, missing) = send_json(
        &app,
        signed_request(
            Method::DELETE,
            &format!("/api/memories/{}", shared.id),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(missing.get("error").is_some());
}
