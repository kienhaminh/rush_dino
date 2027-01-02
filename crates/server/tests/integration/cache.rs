use std::time::Duration;

use crate::common::{MockModel, send_json, signed_request, test_app, text_chunk};
use axum::http::{Method, StatusCode};
use rushdino_server::runtime::ConversationEvent;
use serde_json::json;

#[tokio::test]
async fn idle_pre_expiry_compaction_fires_with_warm_prefix_and_cancels_on_activity() {
    let model = MockModel::new(vec![
        text_chunk("Reply 1"),
        text_chunk("Reply 2"),
        text_chunk("Reply 3"),
        text_chunk("Reply 4"),
        text_chunk("Compacted summary before expiry."),
    ]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    // 4 turns = 8 messages (> DEFAULT_COMPACTION_KEEP_RECENT = 6) so a safe prefix exists.
    for msg in ["Turn 1", "Turn 2", "Turn 3", "Turn 4"] {
        let (status, _) = send_json(
            &app,
            signed_request(Method::POST, "/api/chat", Some(json!({ "message": msg }))),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    // Short chats below the default token threshold must not register idle timers.
    assert_eq!(state.cache.pending_count(), 0);

    // Pause clock only across the scheduler deadline checks so SQLite pool setup/writes never time out.
    tokio::time::pause();

    // Scheduling and immediately cancelling prevents any compaction call and clears the queue.
    state.cache.schedule_with_threshold(
        state.clone(),
        "main".into(),
        "desktop".into(),
        Duration::from_millis(40),
        1,
    );
    assert_eq!(state.cache.pending_count(), 1);
    state.cache.cancel("desktop");
    assert_eq!(state.cache.pending_count(), 0);
    tokio::time::advance(Duration::from_millis(80)).await;
    tokio::task::yield_now().await;
    assert_eq!(model.recorded_requests().len(), 4);

    // Scheduling without interruption triggers warm-cache compaction before cache expiry.
    let mut events = state.bus.subscribe("desktop");
    state.cache.schedule_with_threshold(
        state.clone(),
        "main".into(),
        "desktop".into(),
        Duration::from_millis(30),
        1,
    );
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(35)).await;
    tokio::time::resume();

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if matches!(events.recv().await, Ok(ConversationEvent::Changed)) {
                break;
            }
        }
    })
    .await
    .expect("expected idle compaction Changed event");

    let reqs = model.recorded_requests();
    assert_eq!(reqs.len(), 5);
    let last_turn = &reqs[3];
    let compact = &reqs[4];

    // Warm-prefix compaction keeps tools[], tool_choice (tools_off=false), thinking_level,
    // prompt_cache_key, and prefix identical to the last turn so cached messages stay valid.
    assert_eq!(compact.prompt_cache_key.as_deref(), Some("desktop"));
    assert!(!compact.tools_off);
    assert_eq!(compact.thinking_level, last_turn.thinking_level);
    assert_eq!(
        compact.tools.as_ref().map(|t| t.len()),
        last_turn.tools.as_ref().map(|t| t.len())
    );
    assert_eq!(compact.messages[0].content, last_turn.messages[0].content);

    // Compaction persisted summary and cleared context_snapshot so the next post-idle turn starts clean.
    let loaded = state.store.load("desktop").await.unwrap();
    assert_eq!(
        loaded.compaction.expect("compaction persisted").summary,
        "Compacted summary before expiry."
    );
    assert!(loaded.context_snapshot.is_none());
    assert_eq!(state.cache.pending_count(), 0);
    state.shutdown.cancel();
}
