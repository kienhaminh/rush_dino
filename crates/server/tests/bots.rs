mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app};
use rushdino_agent::session::SessionStore;
use rushdino_server::store::{BotStore, BotUpdate, MAIN_BOT_ID};
use serde_json::json;

#[tokio::test]
async fn bot_store_seeds_main_with_empty_instructions_and_updates_cleanly() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let bots = BotStore::new(store.pool().clone()).await.unwrap();

    let main = bots.get(MAIN_BOT_ID).await.unwrap();
    assert_eq!(main.id, MAIN_BOT_ID);
    assert_eq!(main.name, "Dino");
    assert_eq!(main.instructions, "");
    assert!(main.as_identity().instructions.is_none());

    let updated = bots
        .update(
            MAIN_BOT_ID,
            BotUpdate {
                name: Some("  Rex  "),
                instructions: Some("  Focus on Rust.  "),
                ..BotUpdate::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.name, "Rex");
    assert_eq!(updated.instructions, "Focus on Rust.");
    assert_eq!(updated.as_identity().instructions, Some("Focus on Rust."));
}

#[tokio::test]
async fn bots_api_exposes_only_editable_instructions_and_updates_via_patch() {
    let (app, _state, _tmp) = test_app(Some(MockModel::new(vec![]))).await;

    let (status, list) = send_json(&app, signed_request(Method::GET, "/api/bots", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["items"][0]["id"], "main");
    assert_eq!(list["items"][0]["systemPrompt"], "");

    let (status, bot) = send_json(&app, signed_request(Method::GET, "/api/bots/main", None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bot["isMain"], true);
    assert_eq!(bot["name"], "Dino");
    assert_eq!(bot["systemPrompt"], "");

    let (status, updated) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            "/api/bots/main",
            Some(json!({ "displayName": "Dino Dev", "systemPrompt": "Focus on Rust." })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["name"], "Dino Dev");
    assert_eq!(updated["systemPrompt"], "Focus on Rust.");
}
