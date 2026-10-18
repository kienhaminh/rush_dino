//! Explicit 👍/👎 feedback over HTTP becomes `user` Observations (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - a rating or correction is not stored, is stored with other than `user` provenance, or
//!   loses the message it evaluates;
//! - text the user quoted from someone else is stored as the user's own words;
//! - resending the same feedback appends a second Observation;
//! - feedback on a Project conversation lands in global scope;
//! - feedback on a user message, an unknown message or with an empty body is accepted, or a
//!   correction of only quoted text is refused as if no correction was sent;
//! - a correction is not retrievable by `memory_search` in the same session.
//!
//! Writes `$CARGO_TARGET_TMPDIR/feedback_observations.json`.
use crate::support::{mock_provider::setup, mock_provider::Mock, server::write_artifact};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

async fn assistant_messages(pool: &sqlx::SqlitePool, conversation: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id=? AND role='assistant' ORDER BY created_at",
    )
    .bind(conversation)
    .fetch_all(pool)
    .await
    .expect("assistant messages")
}

async fn count(pool: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM observations")
        .fetch_one(pool)
        .await
        .expect("count")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn feedback_is_stored_as_user_observations() {
    let home = tempfile::tempdir().expect("home");
    let mock = Mock::new("Indent with spaces.".to_owned());
    let (api, pool) = setup(home.path(), mock.clone()).await;

    api.turn("desktop", "How should I indent?").await;
    let message = assistant_messages(&pool, "desktop").await.pop().unwrap();
    let path = format!("/api/conversations/desktop/messages/{message}/feedback");

    let body = json!({"rating": "down",
        "correction": "Use tabs in this repo.\n> spaces are the team default, says Bob\nNever spaces."});
    let corrected = api.post(&path, body.clone()).await;
    assert_eq!(corrected["provenance"], "user", "{corrected}");
    assert_eq!(corrected["kind"], "correction", "{corrected}");
    assert_eq!(corrected["signal"], "thumbs_down", "{corrected}");
    assert_eq!(corrected["projectId"], Value::Null, "{corrected}");
    assert_eq!(corrected["evidence"]["messageId"], message.as_str());
    assert_eq!(corrected["evidence"]["conversationId"], "desktop");
    let content = corrected["content"].as_str().unwrap();
    assert!(content.contains("Use tabs in this repo."), "{content}");
    assert!(content.contains("Never spaces."), "{content}");
    assert!(
        !content.contains("Bob"),
        "a quoted span became user text: {content}"
    );
    assert_eq!(
        corrected["evidence"]["thirdPartyQuotes"],
        json!(["spaces are the team default, says Bob"])
    );

    let before = count(&pool).await;
    let again = api.post(&path, body).await;
    assert_eq!(again["id"], corrected["id"], "resent feedback duplicated");
    assert_eq!(count(&pool).await, before);

    let rated = api.post(&path, json!({"rating": "up"})).await;
    assert_eq!(rated["kind"], "feedback", "{rated}");
    assert_eq!(rated["signal"], "thumbs_up", "{rated}");
    assert_eq!(rated["provenance"], "user", "{rated}");
    assert_ne!(rated["id"], corrected["id"]);

    let user_message: String = sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id='desktop' AND role='user' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut refusals = Vec::new();
    for (target, body, status) in [
        (
            user_message.as_str(),
            json!({"rating": "up"}),
            StatusCode::NOT_FOUND,
        ),
        ("missing", json!({"rating": "up"}), StatusCode::NOT_FOUND),
        (message.as_str(), json!({}), StatusCode::BAD_REQUEST),
        (
            message.as_str(),
            json!({"rating": "up", "correction": "   "}),
            StatusCode::BAD_REQUEST,
        ),
        (
            message.as_str(),
            json!({"correction": "x".repeat(4001)}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (got, response) = api
            .call(
                Method::POST,
                &format!("/api/conversations/desktop/messages/{target}/feedback"),
                Some(body.clone()),
            )
            .await;
        assert_eq!(got, status, "{body}: {response}");
        refusals.push(json!({"target": target, "status": got.as_u16()}));
    }
    // Only quoted text: refused for what it is, not as a missing correction.
    let (got, response) = api
        .call(
            Method::POST,
            &path,
            Some(json!({"correction": "> spaces are fine, says Bob"})),
        )
        .await;
    assert_eq!(got, StatusCode::BAD_REQUEST, "{response}");
    assert!(
        response.to_string().contains("only quoted text"),
        "{response}"
    );
    let (got, _) = api
        .call(Method::POST, &path, Some(json!({"rating": "sideways"})))
        .await;
    assert!(got.is_client_error(), "{got}");
    assert_eq!(count(&pool).await, before + 1);

    // Feedback on a Project conversation stays in that Project's scope.
    let project = api.post("/api/projects", json!({"name": "alpha"})).await;
    let project_id = project["id"].as_str().unwrap().to_owned();
    let ack = api
        .turn_with(
            "desktop",
            "Plan the alpha release.",
            json!({"project_id": project_id}),
        )
        .await;
    let run = ack["run_id"].as_str().expect("Project run id");
    let done = api
        .get(&format!(
            "/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    let project_message: String = sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id='desktop' AND role='assistant' \
         AND id IN ('project-ack-' || ?1, 'project-result-' || ?1) LIMIT 1",
    )
    .bind(run)
    .fetch_one(&pool)
    .await
    .expect("Project response in the desktop conversation");
    let scoped = api
        .post(
            &format!("/api/conversations/desktop/messages/{project_message}/feedback"),
            json!({"rating": "down", "correction": "Alpha releases go out on Tuesdays."}),
        )
        .await;
    assert_eq!(scoped["projectId"], project_id.as_str(), "{scoped}");

    // The correction is retrievable in the same session.
    api.turn(
        "desktop",
        &format!("call memory_search {}", json!({"query": "tabs repo"})),
    )
    .await;
    let search = mock
        .requests
        .lock()
        .unwrap()
        .last()
        .and_then(|request| {
            request["messages"]
                .as_array()?
                .iter()
                .rev()
                .find(|message| message["role"] == "tool")
                .and_then(|message| message["content"].as_str())
                .map(str::to_owned)
        })
        .expect("memory_search result");
    let search: Value = serde_json::from_str(&search).expect("search JSON");
    let hit = search["observations"]
        .as_array()
        .and_then(|hits| hits.iter().find(|hit| hit["id"] == corrected["id"]))
        .cloned()
        .unwrap_or_else(|| panic!("the correction is not searchable: {search}"));
    assert_eq!(hit["provenance"], "user");
    assert!(
        !search["observations"].to_string().contains("Tuesdays"),
        "Project feedback leaked into a global search: {search}"
    );

    write_artifact(
        "feedback_observations.json",
        &json!({"corrected": corrected, "rated": rated, "scoped": scoped,
            "refusals": refusals, "search": search}),
    );
}

/// A reply streamed over the chat socket names the message it saved; without it the desktop
/// app keeps a local id, so its seen report and rating of a live reply are refused as unknown.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_streamed_reply_names_its_saved_message() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{client::IntoClientRequest, Message},
    };

    let home = tempfile::tempdir().expect("home");
    let (api, pool) = setup(home.path(), Mock::new("Use tabs.".to_owned())).await;
    let mut request = (api.base.replacen("http://", "ws://", 1) + "/api/ws/chat")
        .into_client_request()
        .expect("websocket request");
    request.headers_mut().insert(
        "authorization",
        api.authorization("GET", "/api/ws/chat", b"")
            .parse()
            .unwrap(),
    );
    let (mut socket, _) = connect_async(request).await.expect("connect websocket");
    socket
        .send(Message::Text(
            // A tool call first, so the turn saves an assistant message before the reply.
            json!({"conversation_id": "desktop", "message": r#"call tool_search {"query":"indent"}"#})
                .to_string(),
        ))
        .await
        .expect("send chat");
    let reply = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") => return payload,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await
    .expect("reply within timeout");
    let _ = socket.close(None).await;

    let saved = assistant_messages(&pool, "desktop").await;
    assert!(
        saved.len() >= 2,
        "the tool call and the reply are saved: {saved:?}"
    );
    let saved = saved.last().expect("saved reply").clone();
    assert_eq!(reply["message_id"], json!(saved), "{reply}");
    let (status, _) = api
        .call(
            Method::POST,
            &format!("/api/conversations/desktop/messages/{saved}/seen"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    write_artifact(
        "streamed_reply_message_id.json",
        &json!({"frame": reply, "savedMessageId": saved, "seenStatus": status.as_u16()}),
    );
}
