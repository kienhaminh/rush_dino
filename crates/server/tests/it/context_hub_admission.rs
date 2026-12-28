//! Retrying an attachment-bearing turn after the server's acknowledgement is lost.
use reqwest::{Method, StatusCode};
use serde_json::json;

use super::context_hub::lose_response;
use crate::support::tool_llm::ToolHarness;

#[tokio::test]
async fn direct_message_survives_lost_ack_without_duplicate_delivery() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut scout_id = String::new();
    for name in ["receipt-scout", "receipt-other"] {
        let (status, result) = h
            .api
            .call(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "name": name, "description": "test", "systemPrompt": "Test bot",
                    "inboxEnabled": true, "greet": false, "create": true
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        if name == "receipt-scout" {
            scout_id = result["id"].as_str().unwrap().to_owned();
        }
    }
    let route = "/api/bots/receipt-scout/messages";
    let request = json!({"requestId":"peer-admission-1", "message":"Read attachment rushdino://source/source-1"});
    lose_response(
        &h.api,
        Method::POST,
        route,
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    let (first, second) = tokio::join!(
        h.api.call(Method::POST, route, Some(request.clone())),
        h.api.call(Method::POST, route, Some(request.clone()))
    );
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(second.0, StatusCode::OK, "{}", second.1);
    assert_eq!(first.1, second.1);
    let id = first.1["messageId"].as_str().unwrap();
    let db = h.state.pool();
    let chat = format!("desktop-peer:{scout_id}");
    assert_eq!(first.1["conversationId"], chat);
    crate::support::server::wait_until("direct admission to settle", || async {
        sqlx::query_scalar::<_, String>("SELECT state FROM runtime_runs WHERE id=? AND conversation_id=? AND state NOT IN ('queued','running')")
            .bind(id).bind(&chat).fetch_optional(db.as_ref()).await.unwrap()
    }).await;
    let run_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runtime_runs WHERE conversation_id=? AND input_text=?",
    )
    .bind(&chat)
    .bind(request["message"].as_str().unwrap())
    .fetch_one(db.as_ref())
    .await
    .unwrap();
    let transcript_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id=? AND role='user' AND content=?",
    )
    .bind(&chat)
    .bind(request["message"].as_str().unwrap())
    .fetch_one(db.as_ref())
    .await
    .unwrap();
    assert_eq!((run_count, transcript_count), (1, 1));
    let (status, _) = h
        .api
        .call(
            Method::POST,
            route,
            Some(json!({"requestId":"peer-admission-1", "message":"different"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = h
        .api
        .call(
            Method::POST,
            "/api/bots/receipt-other/messages",
            Some(request),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    h.stop().await;
}

#[tokio::test]
async fn space_file_message_survives_lost_ack_without_a_second_post() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let space = crate::personal_space::local_space(
        &h.api,
        &[("source.txt", "text"), ("other.txt", "text")],
    )
    .await;
    let root = format!("/api/spaces/{space}");
    let route = format!("{root}/files/messages");
    let request = json!({"path":"source.txt", "requestId":"space-admission-1", "message":"Read attachment rushdino://source/source-2"});
    lose_response(
        &h.api,
        Method::POST,
        &route,
        &serde_json::to_vec(&request).unwrap(),
    )
    .await;
    let (status, sent) = h
        .api
        .call(Method::POST, &route, Some(request.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let (status, repeated) = h
        .api
        .call(Method::POST, &route, Some(request.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{repeated}");
    assert_eq!(sent["message"]["id"], repeated["message"]["id"]);
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    let authors: Vec<_> = chat["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["author"] == "operator")
        .collect();
    assert_eq!(authors, [true, false], "one post, one answer: {chat}");
    let changed =
        json!({"path":"source.txt", "requestId":"space-admission-1", "message":"different"});
    let (status, response) = h.api.call(Method::POST, &route, Some(changed)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{response}");
    h.stop().await;
}
