use std::{sync::Arc, time::Duration};

use super::*;
use crate::tracing::TraceStore;

#[tokio::test]
async fn records_only_measured_nonnegative_first_token_times() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::db::init_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(pool.as_ref())
        .await
        .unwrap();
    let store = TraceStore::new(pool.clone(), vec![], 2000, 32);
    let trace = TraceContext::new(store, "ttft", None, "openai", "test", "apikey", None);
    let request: ChatRequest = serde_json::from_value(serde_json::json!({"messages": []})).unwrap();
    for (index, ttft_ms) in [Some(125), Some(0), None, Some(-1)].into_iter().enumerate() {
        let response = ChatResponse {
            content: index.to_string(),
            tool_calls: vec![],
            rich_content: None,
            usage: Some(Usage::default()),
            finish_reason: "stop".into(),
            total_ms: Some(900),
            ttft_ms,
            thinking: None,
        };
        note_llm_ok(
            Some(&trace),
            &LlmCall::start(&request, Purpose::Chat),
            &response,
            response.usage.as_ref(),
        );
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call'")
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            if count == 4 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let values: Vec<String> = sqlx::query_scalar(
        "SELECT attributes_json FROM trace_spans WHERE kind = 'llm_call' ORDER BY output_excerpt",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    let values: Vec<Value> = values
        .iter()
        .map(|v| serde_json::from_str(v).unwrap())
        .collect();
    assert_eq!(values[0]["ttftMs"], 125);
    assert_eq!(values[1]["ttftMs"], 0);
    assert!(values[2].get("ttftMs").is_none());
    assert!(values[3].get("ttftMs").is_none());
}
