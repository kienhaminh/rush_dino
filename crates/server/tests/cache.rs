mod common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk};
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
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(model.recorded_requests().len(), 4);

    // Scheduling without interruption triggers warm-cache compaction before cache expiry.
    state.cache.schedule_with_threshold(
        state.clone(),
        "main".into(),
        "desktop".into(),
        Duration::from_millis(30),
        1,
    );
    for _ in 0..40 {
        if model.recorded_requests().len() >= 5 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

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
    for _ in 0..20 {
        let loaded = state.store.load("desktop").await.unwrap();
        if loaded.compaction.is_some() {
            assert_eq!(
                loaded.compaction.unwrap().summary,
                "Compacted summary before expiry."
            );
            assert!(loaded.context_snapshot.is_none());
            assert_eq!(state.cache.pending_count(), 0);
            state.shutdown.cancel();
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!("expected idle compaction checkpoint to persist");
}
