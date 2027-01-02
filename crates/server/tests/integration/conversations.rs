use crate::common::{MockModel, send_json, signed_request, test_app, text_chunk};
use axum::http::{Method, StatusCode};
use futures::StreamExt;
use rushdino_server::runtime::LiveDelta;
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn seeds_desktop_session_and_supports_create_and_reset() {
    let model = MockModel::new(vec![text_chunk("Short reply")]);
    let (app, _state, _tmp) = test_app(Some(model)).await;

    let (status, list) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], "desktop");
    assert_eq!(items[0]["title"], "Main");

    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/conversations",
            Some(json!({ "title": "Side thread" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["title"], "Side thread");

    let (status, reply) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "ping" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["content"], "Short reply");
    assert_eq!(reply["status"], "completed");

    let (status, _) = send_json(
        &app,
        signed_request(Method::POST, "/api/conversations/desktop/reset", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    assert!(updates["messages"].as_array().unwrap().is_empty());

    let (_, after_reset) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations", None),
    )
    .await;
    assert!(
        after_reset["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "desktop" && s["title"] == "Main")
    );
}

#[tokio::test]
async fn paginates_conversation_messages_with_older_cursor() {
    let model = MockModel::new(vec![text_chunk("a1"), text_chunk("a2")]);
    let (app, _state, _tmp) = test_app(Some(model)).await;

    for msg in ["q1", "q2"] {
        let (status, _) = send_json(
            &app,
            signed_request(Method::POST, "/api/chat", Some(json!({ "message": msg }))),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    let (_, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    let all = updates["messages"].as_array().unwrap();
    assert_eq!(all.len(), 4);
    let before = all[2]["order"]["position"].as_str().unwrap();

    let (status, page) = send_json(
        &app,
        signed_request(
            Method::GET,
            &format!("/api/conversations/desktop/messages?before={before}&limit=2"),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let msgs = page["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["message"]["content"], "q1");
    assert_eq!(msgs[1]["message"]["content"], "a1");
}

#[tokio::test]
async fn sse_events_endpoint_streams_changed_and_delta_frames() {
    let (app, state, _tmp) = test_app(Some(MockModel::new(vec![]))).await;

    let res = app
        .clone()
        .oneshot(signed_request(
            Method::GET,
            "/api/conversations/desktop/events",
            None,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    state.bus.emit_delta(
        "desktop",
        LiveDelta {
            run_id: "r1".into(),
            text_delta: "hi".into(),
            thinking_delta: String::new(),
            reset: false,
        },
    );
    state.bus.emit_changed("desktop");

    let mut stream = res.into_body().into_data_stream();
    let mut collected = String::new();
    for _ in 0..2 {
        let frame = stream.next().await.unwrap().unwrap();
        collected.push_str(&String::from_utf8_lossy(&frame));
    }
    assert!(collected.contains("event: delta"));
    assert!(collected.contains("\"text_delta\":\"hi\""));
    assert!(collected.contains("event: changed"));

    // Cancelling server shutdown must terminate open SSE streams immediately so graceful shutdown
    // never hangs.
    state.shutdown.cancel();
    let ended = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
        .await
        .expect("SSE stream should close promptly on shutdown");
    assert!(ended.is_none());
}
