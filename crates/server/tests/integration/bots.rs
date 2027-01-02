use crate::common::{MockModel, send_json, signed_request, test_app};
use axum::http::{Method, StatusCode};
use rushdino_server::store::{BotUpdate, MAIN_BOT_ID};
use serde_json::json;

#[tokio::test]
async fn bot_store_and_api_seed_main_and_update_cleanly() {
    let (app, state, _tmp) = test_app(Some(MockModel::new(vec![]))).await;

    let main = state.bots.get(MAIN_BOT_ID).await.unwrap();
    assert_eq!(main.id, MAIN_BOT_ID);
    assert_eq!(main.name, "Dino");
    assert_eq!(main.instructions, "");
    assert!(main.as_identity().instructions.is_none());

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

    let trimmed = state
        .bots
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
    assert_eq!(trimmed.name, "Rex");
    assert_eq!(trimmed.instructions, "Focus on Rust.");
    assert_eq!(trimmed.as_identity().instructions, Some("Focus on Rust."));
}
