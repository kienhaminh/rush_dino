use std::sync::Arc;

use chrono::{Duration, Utc};
use reqwest::Method;
use serde_json::json;

use crate::support::{server::wait_until, tool_llm::ToolHarness};

#[tokio::test]
async fn fresh_installation_has_heartbeat_enabled_without_idle_model_calls() {
    let home = tempfile::tempdir().unwrap();
    let harness = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;

    let settings = harness.api.get("/api/heartbeat/settings").await;
    assert_eq!(settings["enabled"], true);

    // Cover startup and real dispatcher ticks while nothing is pending.
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert!(harness.requests.lock().unwrap().is_empty());

    let (status, updated) = harness
        .api
        .call(
            Method::PUT,
            "/api/heartbeat/settings",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(updated["enabled"], false);
    harness.stop().await;
}

#[tokio::test]
async fn heartbeat_wakes_on_pending_backlog_and_cools_down_on_heartbeat_ok() {
    let home = tempfile::tempdir().unwrap();
    let harness = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let pool = harness.state.pool();
    let main_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();

    *harness.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let messages = body["messages"].as_array()?;
        let user = crate::support::text_of(messages.last()?);
        user.contains("periodic Heartbeat wake")
            .then(|| "HEARTBEAT_OK".to_owned())
    }));

    let old = (Utc::now() - Duration::minutes(30)).to_rfc3339();
    sqlx::query(
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, kind, state, created_at) \
         VALUES ('hb-m1', 'operator', ?1, 'Check pending backlog', 'request', 'failed', ?2)",
    )
    .bind(&main_id)
    .bind(&old)
    .execute(pool.as_ref())
    .await
    .unwrap();

    wait_until("heartbeat wake LLM call", || async {
        (!harness.requests.lock().unwrap().is_empty()).then_some(())
    })
    .await;

    wait_until("heartbeat outcome recorded", || async {
        let outcome = sqlx::query_scalar::<_, Option<String>>(
            "SELECT last_outcome FROM bot_heartbeat_state WHERE bot_id = ?1",
        )
        .bind(&main_id)
        .fetch_optional(pool.as_ref())
        .await
        .ok()
        .flatten()
        .flatten();
        (outcome.as_deref() == Some("noop")).then_some(())
    })
    .await;

    {
        let requests = harness.requests.lock().unwrap();
        let first = &requests[0];
        let messages = first["messages"].as_array().unwrap();
        let system = crate::support::text_of(&messages[0]);
        assert!(system.starts_with("# Identity\n\nYou are Dino."));
        assert_eq!(
            system
                .matches(rushdino_agent::system_prompt::SYSTEM_PROMPT.trim())
                .count(),
            1
        );
        assert!(!system.contains("# Environment"));
        assert!(!system.contains("Heartbeat wake"));
        let user = crate::support::text_of(messages.last().unwrap());
        assert_eq!(user.matches("periodic Heartbeat wake").count(), 1);
        assert!(user.contains("failed inbox message"));
        let tools: Vec<_> = first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str())
            .collect();
        assert!(tools.contains(&"tool_search"));
        assert!(!tools.contains(&"message_bot"));
    }
    // Silent HEARTBEAT_OK must not post into desktop chat and must cool down.
    let desktop_msgs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id = 'desktop' AND role = 'assistant'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(desktop_msgs, 0);
    let reply_routes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM peer_inbox_runs p JOIN bot_messages m ON p.message_id=m.id WHERE m.kind='heartbeat'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(
        reply_routes, 0,
        "heartbeat must not recover as a peer reply"
    );

    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    assert_eq!(harness.requests.lock().unwrap().len(), 1);
    harness.stop().await;
}
