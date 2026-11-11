//! Two desktop turns over the WebSocket show up in `/api/metrics`: totals,
//! a zero-filled timeline per range, and the per-model breakdown. Writes the
//! 24h response to `$CARGO_TARGET_TMPDIR/metrics.json`.
use crate::support;
use crate::support::signed::serve;

use std::{path::Path, time::Duration};

use axum::{routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use serde_json::{json, Value};
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn mock_completions(Json(_body): Json<Value>) -> String {
    let text = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "metrics reply"}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {
            "prompt_tokens": 500,
            "completion_tokens": 40,
            "total_tokens": 540,
            "prompt_tokens_details": {"cached_tokens": 256},
        },
    });
    format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn chat_over_socket(base: &str, conversation_id: &str) {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&ws_url).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": conversation_id, "message": "hello"}).to_string(),
        ))
        .await
        .expect("send chat");
    let finished = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") => return,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await;
    finished.expect("reply within timeout");
    let _ = socket.close(None).await;
}

async fn metrics(base: &str, query: &str) -> reqwest::Response {
    reqwest::get(format!("{base}/api/metrics?{query}"))
        .await
        .expect("get metrics")
}

async fn run(home: &Path) -> Value {
    let mock = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
    )
    .await;
    let mut config =
        rushdino_common::AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "metrics-mock".to_owned(),
        name: "metrics-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("metrics-mock", "gpt-6.1-terra"));
    let mut credentials = rushdino_common::CredentialsConfig::default();
    credentials.profiles.insert(
        "metrics-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    let base = serve(app).await;

    chat_over_socket(&base, "desktop").await;
    chat_over_socket(&base, "desktop").await;

    // Trace spans are persisted asynchronously after the provider call finishes.
    let day: Value = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let day: Value = metrics(&base, "range=24h&tzOffsetMinutes=420")
                .await
                .json()
                .await
                .expect("metrics json");
            if day["totals"]["llmCalls"].as_i64().unwrap_or(0) >= 2 {
                break day;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("two LLM calls appear in metrics within timeout");
    let totals = &day["totals"];
    let pool = support::server::open_db(home).await;
    let measured: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call' AND json_type(attributes_json, '$.ttftMs') = 'integer' AND json_extract(attributes_json, '$.ttftMs') >= 0",
    ).fetch_one(&pool).await.unwrap();
    assert_eq!(
        measured, 2,
        "streamed calls persist measured first-token timings"
    );
    assert!(
        totals["avgTtftMs"].as_f64().is_some_and(|ms| ms >= 0.0),
        "{totals}"
    );
    assert!(day["timeline"].as_array().unwrap().last().unwrap()["avgTtftMs"].is_number());

    assert_eq!(day["bucketUnit"], "hour", "{day}");
    assert_eq!(day["timeline"].as_array().map(Vec::len), Some(24), "{day}");
    assert_eq!(totals["llmCalls"], 2, "{totals}");
    assert_eq!(totals["promptTokens"], 1000, "{totals}");
    assert_eq!(totals["completionTokens"], 80, "{totals}");
    assert_eq!(totals["cacheReadTokens"], 512, "{totals}");
    assert!(totals["runs"].as_i64().unwrap_or(0) >= 2, "{totals}");
    assert!(totals["messages"].as_i64().unwrap_or(0) >= 4, "{totals}");

    let last = day["timeline"].as_array().and_then(|b| b.last()).cloned();
    let last = last.expect("current bucket");
    assert_eq!(
        last["llmCalls"], 2,
        "latest bucket holds today's turns: {last}"
    );
    assert_eq!(last["promptTokens"], 1000, "{last}");

    let model = &day["models"][0];
    assert_eq!(model["model"], "gpt-6.1-terra", "{day}");
    assert_eq!(model["totalTokens"], 1080, "{model}");

    for (range, buckets) in [("7d", 7), ("30d", 30)] {
        let body: Value = metrics(&base, &format!("range={range}&tzOffsetMinutes=-300"))
            .await
            .json()
            .await
            .expect("metrics json");
        assert_eq!(body["bucketUnit"], "day", "{body}");
        assert_eq!(
            body["timeline"].as_array().map(Vec::len),
            Some(buckets),
            "{body}"
        );
        assert_eq!(body["totals"]["llmCalls"], 2, "{body}");
    }

    let invalid = metrics(&base, "range=1y").await;
    assert!(invalid.status().is_client_error(), "{}", invalid.status());

    day
}

#[tokio::test]
async fn metrics_aggregate_desktop_turns_by_range() {
    let home = tempfile::tempdir().expect("temp home");
    let body = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("metrics.json");
    std::fs::write(&path, serde_json::to_string_pretty(&body).unwrap()).expect("write artifact");
}

// A call can finish before its enclosing chat turn writes the legacy usage ledger.
#[tokio::test]
async fn metrics_include_trace_only_calls_without_counting_turn_ledger_twice() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![], "unused").await;
    let pool = support::server::open_db(home.path()).await;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("INSERT INTO trace_spans (span_id, trace_id, kind, name, status, provider, model, prompt_tokens, completion_tokens, cache_read_tokens, cost_micro_usd, duration_ms, started_at, created_at) VALUES ('metrics-call', 'metrics-turn', 'llm_call', 'llm_call', 'ok', 'openai', 'gpt-4.1', 500, 40, 256, 1200, 250, ?1, ?1)")
        .bind(&now).execute(&pool).await.unwrap();
    let base = serve(app).await;
    let body: Value = metrics(&base, "range=24h&tzOffsetMinutes=540")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(body["totals"]["llmCalls"], 1, "{body}");
    assert_eq!(body["totals"]["totalTokens"], 540, "{body}");
    assert_eq!(body["totals"]["cacheReadTokens"], 256);
    assert_eq!(body["totals"]["avgLatencyMs"], 250.0);
    assert_eq!(body["models"][0]["totalTokens"], 540);
    assert_eq!(
        body["timeline"].as_array().unwrap().last().unwrap()["llmCalls"],
        1
    );
    assert_eq!(body["totals"]["estimatedCostUsd"], 0.0012);
    sqlx::query("INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES ('legacy', 'test', 'desktop', ?1, ?1)")
        .bind(&now).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO usage_metrics (id, conversation_id, provider, model, prompt_tokens, completion_tokens, total_tokens, created_at) VALUES ('legacy', 'legacy', 'openai', 'gpt-4.1', 500, 40, 540, ?1)")
        .bind(&now).execute(&pool).await.unwrap();
    let with_ledger: Value = metrics(&base, "range=24h&tzOffsetMinutes=540")
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(with_ledger["totals"]["llmCalls"], 1);
    assert_eq!(with_ledger["totals"]["totalTokens"], 540);
    for retention_days in [30, 0] {
        rushdino_agent::tracing::retention::run(
            &pool,
            retention_days,
            chrono::Utc::now() + chrono::Duration::days(2),
        )
        .await
        .unwrap();
        let rolled: Value = metrics(&base, "range=7d&tzOffsetMinutes=540")
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(rolled["totals"]["llmCalls"], 1, "{rolled}");
        assert_eq!(rolled["totals"]["totalTokens"], 540, "{rolled}");
        assert_eq!(rolled["models"][0]["provider"], "openai");
        assert_eq!(
            rolled["timeline"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b["promptTokens"].as_i64().unwrap())
                .sum::<i64>(),
            500
        );
        let compared: Value = reqwest::Client::new()
            .get(format!("{base}/api/metrics/compare"))
            .query(&[
                ("from", rolled["since"].as_str().unwrap()),
                ("groupBy", "model"),
            ])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            compared["groups"][0]["figures"]["calls"], rolled["totals"]["llmCalls"],
            "{compared}"
        );
        assert_eq!(
            compared["groups"][0]["figures"]["tokens"]["prompt"],
            rolled["totals"]["promptTokens"]
        );
    }
    support::server::write_artifact("metrics_trace_only.json", &body);
}
