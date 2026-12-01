use crate::support;

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{Json, Router, extract::State, routing::post};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use serde_json::{Value, json};
use sqlx::SqlitePool;

#[derive(Clone)]
struct MockProvider {
    calls: Arc<AtomicUsize>,
}

async fn completions(State(mock): State<MockProvider>, Json(_request): Json<Value>) -> String {
    let call = mock.calls.fetch_add(1, Ordering::SeqCst);
    let reply = json!({
        "id": format!("cache-{call}"),
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "cache metrics reply"}, "finish_reason": "stop"}],
    });
    let usage = match call {
        0 => Some(json!({
            "prompt_tokens": 1200,
            "completion_tokens": 20,
            "total_tokens": 1220,
            "prompt_tokens_details": {"cached_tokens": 0},
        })),
        1 => Some(json!({
            "prompt_tokens": 1000,
            "completion_tokens": 20,
            "total_tokens": 1020,
            "prompt_tokens_details": {"cached_tokens": 600},
        })),
        2 => Some(json!({
            "prompt_tokens": 800,
            "completion_tokens": 20,
            "total_tokens": 820,
        })),
        3 => Some(json!({
            "prompt_tokens": 400,
            "completion_tokens": 20,
            "total_tokens": 420,
            "prompt_tokens_details": {"cached_tokens": 100},
        })),
        _ => None,
    };
    let usage_event = usage
        .map(|usage| {
            format!(
                "data: {}\n\n",
                json!({"id": format!("cache-{call}"), "object": "chat.completion.chunk", "choices": [], "usage": usage})
            )
        })
        .unwrap_or_default();
    format!("data: {reply}\n\n{usage_event}data: [DONE]\n\n")
}

async fn metrics(base: &str, query: &str) -> (reqwest::StatusCode, Value) {
    let response = reqwest::get(format!("{base}/api/metrics/prompt-cache?{query}"))
        .await
        .expect("get prompt cache metrics");
    let status = response.status();
    let body = response.json().await.expect("prompt cache metrics json");
    (status, body)
}

async fn wait_for_recorded_calls(pool: &SqlitePool, expected: i64) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call'")
                    .fetch_one(pool)
                    .await
                    .expect("count provider traces");
            if count >= expected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("provider trace spans persisted");
}

async fn seed_capped_history(pool: &SqlitePool, conversation_id: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    for index in 0..501 {
        let span_id = format!("cap-{index:03}");
        sqlx::query(
            "INSERT INTO trace_spans \
             (span_id, trace_id, kind, name, status, conversation_id, attributes_json, \
              provider, model, prompt_tokens, cache_read_tokens, started_at, created_at) \
             VALUES (?1, 'cap-trace', 'llm_call', 'llm_call', 'ok', ?2, \
                     '{\"breakdownScaled\":true}', 'openai', 'gpt-6.1-terra', 1, 0, ?3, ?3)",
        )
        .bind(span_id)
        .bind(conversation_id)
        .bind(&now)
        .execute(pool)
        .await
        .expect("seed measured call for truncation coverage");
    }
}

async fn seed_invalid_and_old_history(pool: &SqlitePool, conversation_id: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    for (span_id, cache_read, started_at) in [
        ("invalid-negative", -1, now.as_str()),
        ("invalid-over-prompt", 101, now.as_str()),
        ("outside-window", 25, "2020-01-01T00:00:00Z"),
    ] {
        sqlx::query(
            "INSERT INTO trace_spans \
             (span_id, trace_id, kind, name, status, conversation_id, attributes_json, \
              provider, model, prompt_tokens, cache_read_tokens, started_at, created_at) \
             VALUES (?1, 'invalid-trace', 'llm_call', 'llm_call', 'ok', ?2, \
                     '{\"breakdownScaled\":true}', 'openai', 'gpt-6.1-terra', 100, ?3, ?4, ?4)",
        )
        .bind(span_id)
        .bind(conversation_id)
        .bind(cache_read)
        .bind(started_at)
        .execute(pool)
        .await
        .expect("seed invalid or old measured call");
    }
}

#[tokio::test]
async fn prompt_cache_history_uses_reported_per_call_usage_and_caps_points() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = MockProvider {
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let mock_base = support::signed::serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(completions)))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config = rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml"))
        .expect("config");
    config.profiles = vec![ProviderProfile {
        id: "cache-history-mock".to_owned(),
        name: "cache-history-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock_base}/v1")),
    }];
    config.chat_model_choice = Some(support::chat_on("cache-history-mock", "gpt-6.1-terra"));
    let mut credentials = rushdino_common::CredentialsConfig::default();
    credentials.profiles.insert(
        "cache-history-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let base = support::signed::serve(app).await;
    let api = support::signed::Signed::new(base.clone(), "unused");
    let pool = support::server::open_db(home.path()).await;

    let other = api
        .post(
            "/api/conversations",
            json!({"source":"session", "title":"Other"}),
        )
        .await;
    let empty = api
        .post(
            "/api/conversations",
            json!({"source":"session", "title":"Empty"}),
        )
        .await;
    let cap = api
        .post(
            "/api/conversations",
            json!({"source":"session", "title":"Capped"}),
        )
        .await;
    let invalid = api
        .post(
            "/api/conversations",
            json!({"source":"session", "title":"Invalid cache reports"}),
        )
        .await;
    let other_id = other["id"].as_str().expect("other conversation id");
    let empty_id = empty["id"].as_str().expect("empty conversation id");
    let cap_id = cap["id"].as_str().expect("capped conversation id");
    let invalid_id = invalid["id"].as_str().expect("invalid conversation id");

    api.turn("desktop", "zero cache report").await;
    api.turn("desktop", "cache hit report").await;
    api.turn("desktop", "cache detail omitted").await;
    api.turn(other_id, "isolated conversation").await;
    api.turn("desktop", "provider usage omitted").await;
    wait_for_recorded_calls(&pool, 5).await;

    let (status, desktop) =
        metrics(&base, "range=7d&tzOffsetMinutes=0&conversationId=desktop").await;
    assert_eq!(status, reqwest::StatusCode::OK, "{desktop}");
    assert_eq!(desktop["range"], "7d", "{desktop}");
    assert!(desktop["since"].as_str().is_some(), "{desktop}");
    assert_eq!(desktop["selectedConversationId"], "desktop", "{desktop}");
    assert_eq!(desktop["truncated"], false, "{desktop}");
    assert_eq!(
        desktop["conversations"].as_array().unwrap().len(),
        2,
        "{desktop}"
    );
    let desktop_conversation = desktop["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|conversation| conversation["id"] == "desktop")
        .expect("desktop is listed");
    assert_eq!(desktop_conversation["title"], "Desktop", "{desktop}");
    assert_eq!(desktop_conversation["calls"], 3, "{desktop}");
    let points = desktop["points"].as_array().expect("chart points");
    assert_eq!(points.len(), 3, "{desktop}");
    assert!(points.windows(2).all(|pair| {
        pair[0]["createdAt"].as_str().unwrap() <= pair[1]["createdAt"].as_str().unwrap()
    }));
    assert!(points.iter().all(|point| point["provider"] == "openai"));
    assert!(points.iter().all(|point| point["model"] == "gpt-6.2-sol"));
    let zero = points
        .iter()
        .find(|point| point["promptTokens"] == 1200)
        .unwrap();
    assert_eq!(zero["cacheReadTokens"], 0, "{zero}");
    assert_eq!(zero["uncachedTokens"], 1200, "{zero}");
    let hit = points
        .iter()
        .find(|point| point["promptTokens"] == 1000)
        .unwrap();
    assert_eq!(hit["cacheReadTokens"], 600, "{hit}");
    assert_eq!(hit["uncachedTokens"], 400, "{hit}");
    let unknown = points
        .iter()
        .find(|point| point["promptTokens"] == 800)
        .unwrap();
    assert!(unknown["cacheReadTokens"].is_null(), "{unknown}");
    assert!(unknown["uncachedTokens"].is_null(), "{unknown}");
    assert!(
        points
            .iter()
            .all(|point| point["callIndex"].as_i64().is_some())
    );
    assert_eq!(
        desktop["summary"],
        json!({
            "calls": 3,
            "reportedCalls": 2,
            "promptTokens": 3000,
            "reportedPromptTokens": 2200,
            "cacheReadTokens": 600,
            "hitRate": 600.0 / 2200.0,
        }),
        "{desktop}"
    );

    let (default_status, default_selection) = metrics(&base, "range=7d&tzOffsetMinutes=0").await;
    assert_eq!(
        default_status,
        reqwest::StatusCode::OK,
        "{default_selection}"
    );
    assert_eq!(
        default_selection["selectedConversationId"], other_id,
        "{default_selection}"
    );
    assert_eq!(
        default_selection["points"].as_array().unwrap().len(),
        1,
        "{default_selection}"
    );
    let other_call = &default_selection["points"][0];
    assert_eq!(other_call["promptTokens"], 400, "{other_call}");
    assert_eq!(other_call["cacheReadTokens"], 100, "{other_call}");

    let (empty_status, empty_selection) = metrics(
        &base,
        &format!("range=7d&tzOffsetMinutes=0&conversationId={empty_id}"),
    )
    .await;
    assert_eq!(empty_status, reqwest::StatusCode::OK, "{empty_selection}");
    assert_eq!(
        empty_selection["selectedConversationId"], empty_id,
        "{empty_selection}"
    );
    assert!(
        empty_selection["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|conversation| conversation["id"] == empty_id && conversation["calls"] == 0)
    );
    assert!(empty_selection["points"].as_array().unwrap().is_empty());
    assert_eq!(empty_selection["summary"]["calls"], 0, "{empty_selection}");
    assert!(empty_selection["summary"]["hitRate"].is_null());

    let (missing_status, missing) = metrics(
        &base,
        "range=7d&tzOffsetMinutes=0&conversationId=does-not-exist",
    )
    .await;
    assert_eq!(missing_status, reqwest::StatusCode::NOT_FOUND, "{missing}");
    let (invalid_status, invalid) = metrics(&base, "range=1y&tzOffsetMinutes=0").await;
    assert_eq!(
        invalid_status,
        reqwest::StatusCode::BAD_REQUEST,
        "{invalid}"
    );

    seed_capped_history(&pool, cap_id).await;
    let (cap_status, capped) = metrics(
        &base,
        &format!("range=7d&tzOffsetMinutes=0&conversationId={cap_id}"),
    )
    .await;
    assert_eq!(cap_status, reqwest::StatusCode::OK, "{capped}");
    assert_eq!(capped["summary"]["calls"], 501, "{capped}");
    assert_eq!(capped["points"].as_array().unwrap().len(), 500, "{capped}");
    assert_eq!(capped["truncated"], true, "{capped}");
    assert_eq!(capped["points"][0]["id"], "cap-001", "{capped}");
    assert_eq!(capped["points"][0]["callIndex"], 2, "{capped}");
    assert_eq!(capped["points"][499]["id"], "cap-500", "{capped}");
    assert_eq!(capped["points"][499]["callIndex"], 501, "{capped}");

    seed_invalid_and_old_history(&pool, invalid_id).await;
    let (invalid_cache_status, invalid_cache) = metrics(
        &base,
        &format!("range=7d&tzOffsetMinutes=0&conversationId={invalid_id}"),
    )
    .await;
    assert_eq!(
        invalid_cache_status,
        reqwest::StatusCode::OK,
        "{invalid_cache}"
    );
    assert_eq!(invalid_cache["summary"]["calls"], 2, "{invalid_cache}");
    assert_eq!(
        invalid_cache["summary"]["promptTokens"], 200,
        "{invalid_cache}"
    );
    assert_eq!(
        invalid_cache["summary"]["reportedCalls"], 0,
        "{invalid_cache}"
    );
    assert_eq!(
        invalid_cache["summary"]["reportedPromptTokens"], 0,
        "{invalid_cache}"
    );
    assert!(invalid_cache["summary"]["hitRate"].is_null());
    assert_eq!(
        invalid_cache["points"].as_array().unwrap().len(),
        2,
        "{invalid_cache}"
    );
    assert!(
        invalid_cache["points"]
            .as_array()
            .unwrap()
            .iter()
            .all(|point| {
                point["cacheReadTokens"].is_null() && point["uncachedTokens"].is_null()
            })
    );

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt-cache-metrics.json");
    std::fs::write(&path, serde_json::to_string_pretty(&desktop).unwrap())
        .expect("write prompt cache metrics artifact");
    let scenarios = json!({
        "defaultSelection": default_selection,
        "emptySelection": empty_selection,
        "capped": capped,
        "invalidCache": invalid_cache,
        "invalidRangeStatus": invalid_status.as_u16(),
        "missingConversationStatus": missing_status.as_u16(),
    });
    let scenario_path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt-cache-metrics-scenarios.json");
    std::fs::write(
        &scenario_path,
        serde_json::to_string_pretty(&scenarios).unwrap(),
    )
    .expect("write prompt cache metrics scenario artifact");
}
