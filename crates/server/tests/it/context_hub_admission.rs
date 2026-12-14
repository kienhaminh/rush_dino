//! Retrying an attachment-bearing turn after the server's acknowledgement is lost.
use reqwest::{Method, StatusCode};
use serde_json::json;

use super::context_hub::lose_response;
use crate::support::tool_llm::ToolHarness;

#[tokio::test]
async fn peer_assignment_survives_lost_ack_without_duplicate_delivery() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut scout_id = String::new();
    for name in ["receipt-scout", "receipt-other"] {
        let (status, result) = h
            .api
            .call(
                Method::POST,
                "/api/agents",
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
    let route = "/api/agents/receipt-scout/assign";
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
    let id = first.1["assignmentId"].as_str().unwrap();
    let db = h.state.pool();
    let wake_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM agent_messages WHERE id=? AND to_agent=?")
            .bind(id)
            .bind(&scout_id)
            .fetch_one(db.as_ref())
            .await
            .unwrap();
    let transcript_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id=? AND role='user' AND content=?",
    )
    .bind(&scout_id)
    .bind(request["message"].as_str().unwrap())
    .fetch_one(db.as_ref())
    .await
    .unwrap();
    assert_eq!((wake_count, transcript_count), (1, 1));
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
            "/api/agents/receipt-other/assign",
            Some(request),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    h.stop().await;
}

#[tokio::test]
async fn space_file_turn_survives_lost_ack_without_duplicate_run() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, space) = h
        .api
        .call(
            Method::POST,
            "/api/spaces",
            Some(json!({"name":"Retry space"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{space}");
    let root = format!("/api/spaces/{}", space["id"].as_str().unwrap());
    for name in ["source.txt", "other.txt"] {
        let (status, file) = h
            .api
            .call(
                Method::POST,
                &format!("{root}/files"),
                Some(json!({"kind":"file", "name":name})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{file}");
    }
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
    assert_eq!(sent["run"]["id"], repeated["run"]["id"]);
    let conversation = sent["file"]["conversationId"].as_str().unwrap();
    let db = h.state.pool();
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM runtime_runs WHERE conversation_id=? AND kind='assistant'",
    )
    .bind(conversation)
    .fetch_one(db.as_ref())
    .await
    .unwrap();
    assert_eq!(count, 1);
    let messages = crate::support::eventually(
        || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM messages WHERE conversation_id=? AND role='user' AND content LIKE '%Read attachment rushdino://source/source-2%'")
                .bind(conversation).fetch_one(db.as_ref()).await.unwrap()
        },
        |count| *count > 0,
    ).await;
    assert_eq!(messages, 1);
    for changed in [
        json!({"path":"source.txt", "requestId":"space-admission-1", "message":"different"}),
        json!({"path":"other.txt", "requestId":"space-admission-1", "message":request["message"]}),
    ] {
        let (status, response) = h.api.call(Method::POST, &route, Some(changed)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{response}");
    }
    h.stop().await;
}
