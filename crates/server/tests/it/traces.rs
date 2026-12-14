//! P1-A1 span store, trace API, and chat-turn instrumentation.
//!
//! A chat turn against a mock provider (one tool call) records a
//! request → llm_call/tool_call tree with tokens, cache tokens, and cost;
//! credential values never appear in excerpts; and a saturated span buffer
//! never fails the turn. Writes `traces.json`, `traces_redaction.json`, and
//! `traces_backpressure.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{server::write_artifact, signed::serve};

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

type Counter = Arc<Mutex<usize>>;

fn sse_tool_call() -> String {
    let args = json!({"command": "printf trace-*.md"});
    let call = json!({
        "index": 0,
        "id": "call_1",
        "type": "function",
        "function": {"name": "bash", "arguments": args.to_string()},
    });
    let chunk = json!({"choices": [{"index": 0, "delta": {"tool_calls": [call]}, "finish_reason": "tool_calls"}]});
    let usage = json!({
        "choices": [],
        "usage": {
            "prompt_tokens": 1200,
            "completion_tokens": 30,
            "total_tokens": 1230,
            "prompt_tokens_details": {"cached_tokens": 1024},
        },
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn sse_text() -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "all done"}, "finish_reason": "stop"}]});
    let usage = json!({
        "choices": [],
        "usage": {
            "prompt_tokens": 800,
            "completion_tokens": 20,
            "total_tokens": 820,
            "prompt_tokens_details": {"cached_tokens": 512},
        },
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn mock_tool_then_text(State(count): State<Counter>, Json(_): Json<Value>) -> String {
    let mut count = count.lock().unwrap();
    *count += 1;
    if *count == 1 {
        sse_tool_call()
    } else {
        sse_text()
    }
}

async fn mock_text_only(Json(_): Json<Value>) -> String {
    sse_text()
}

fn profile(mock: &str) -> ProviderProfile {
    ProviderProfile {
        id: "trace-mock".to_owned(),
        name: "trace-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }
}

fn config(mock: &str) -> AppConfig {
    AppConfig {
        profiles: vec![
            profile(mock),
            ProviderProfile {
                id: "default-openai".to_owned(),
                name: "default-openai".to_owned(),
                provider_kind: Provider::OpenAI,
                auth_method: AuthMethod::ApiKey,
                base_url: None,
            },
        ],
        chat_model_choice: Some(support::chat_on("trace-mock", "gpt-5.4")),
        ..Default::default()
    }
}

fn credentials(secret: &str) -> CredentialsConfig {
    let mut credentials = CredentialsConfig {
        tinyfish_api_key: Some(secret.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "trace-mock".to_owned(),
        ProfileSecrets {
            access_token: Some(secret.to_owned()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "default-openai".to_owned(),
        ProfileSecrets {
            api_key: Some(secret.to_owned()),
            ..Default::default()
        },
    );
    credentials
}

async fn post_chat(base: &str, message: &str) -> Value {
    let response = reqwest::Client::new()
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": message, "profile_id": "trace-mock", "model": "gpt-5.4"}))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .expect("post chat");
    let status = response.status();
    assert!(
        status.is_success(),
        "chat status {status}: {}",
        response.text().await.unwrap_or_default()
    );
    response.json().await.expect("chat json")
}

/// With `settled`, waits for the root's final trace write before reading aggregates.
async fn poll_list(base: &str, query: &str, settled: bool) -> Value {
    tokio::time::timeout(Duration::from_secs(25), async {
        let mut finished_root = None;
        loop {
            let list: Value = reqwest::get(format!("{base}/api/traces{query}"))
                .await
                .expect("list traces")
                .json()
                .await
                .expect("traces json");
            if let Some(root) = list["items"].as_array().and_then(|items| items.first()) {
                let root_id = root["rootSpanId"].as_str().expect("root span id");
                if !settled || finished_root.as_deref() == Some(root_id) {
                    return list;
                }
                if root["status"] != "running" {
                    let trace_id = root["traceId"].as_str().expect("trace id");
                    let detail: Value = reqwest::get(format!("{base}/api/traces/{trace_id}"))
                        .await
                        .expect("trace detail")
                        .json()
                        .await
                        .expect("trace JSON");
                    // Runtime-backed status may close before the asynchronous span writer.
                    if detail["root"]["span"]["outputExcerpt"].is_string() {
                        finished_root = Some(root_id.to_owned());
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("traces appear")
}

fn excerpts(spans: &[Value]) -> Vec<String> {
    spans
        .iter()
        .flat_map(|span| {
            [
                span["inputExcerpt"].as_str().unwrap_or_default(),
                span["outputExcerpt"].as_str().unwrap_or_default(),
            ]
        })
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn chat_turn_records_parent_child_tree_with_tokens_and_cost() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = serve(
        Router::new()
            .merge(support::responses_mock::routes(post(mock_tool_then_text)))
            .with_state(Arc::new(Mutex::new(0usize))),
    )
    .await;
    let app =
        support::build_test_app(home.path(), config(&mock), credentials("fixture-only-key")).await;
    let base = serve(app).await;

    let chat = post_chat(&base, "please greet me").await;
    assert_eq!(chat["status"], "completed", "{chat}");

    let list = poll_list(&base, "?conversationId=desktop&limit=10", true).await;
    let trace_id = list["items"][0]["traceId"]
        .as_str()
        .expect("traceId")
        .to_owned();
    let root = &list["items"][0];
    assert_eq!(root["promptTokens"], 2000, "{root}");
    assert_eq!(root["completionTokens"], 50, "{root}");
    assert_eq!(root["cacheReadTokens"], 1536, "{root}");
    assert_eq!(root["costMicroUsd"], 2294, "{root}");
    assert_eq!(root["spanCount"], 4, "{root}");

    let detail: Value = reqwest::get(format!("{base}/api/traces/{trace_id}"))
        .await
        .expect("get trace")
        .json()
        .await
        .expect("trace json");
    assert_eq!(detail["traceId"], trace_id);
    let tree = &detail["root"];
    assert_eq!(tree["span"]["kind"], "request", "{tree}");
    assert_eq!(tree["span"]["status"], "ok", "{tree}");
    assert!(
        tree["span"]["inputExcerpt"]
            .as_str()
            .unwrap_or_default()
            .contains("please greet me"),
        "{tree}",
    );
    let kinds: Vec<&str> = tree["children"]
        .as_array()
        .expect("children")
        .iter()
        .map(|child| child["span"]["kind"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(kinds, vec!["llm_call", "tool_call", "llm_call"], "{tree}");

    let children = tree["children"].as_array().expect("children");
    let llm_first = &children[0]["span"];
    assert_eq!(llm_first["promptTokens"], 1200, "{llm_first}");
    assert_eq!(llm_first["completionTokens"], 30, "{llm_first}");
    assert_eq!(llm_first["cacheReadTokens"], 1024, "{llm_first}");
    assert_eq!(llm_first["costMicroUsd"], 1146, "{llm_first}");
    let tool = &children[1]["span"];
    assert_eq!(tool["name"], "bash", "{tool}");
    assert_eq!(tool["status"], "ok", "{tool}");
    assert!(
        tool["inputExcerpt"]
            .as_str()
            .unwrap_or_default()
            .contains("trace-*.md"),
        "{tool}",
    );
    let llm_second = &children[2]["span"];
    assert_eq!(llm_second["promptTokens"], 800, "{llm_second}");
    assert_eq!(llm_second["cacheReadTokens"], 512, "{llm_second}");
    assert_eq!(llm_second["costMicroUsd"], 1148, "{llm_second}");

    for text in excerpts(detail["spans"].as_array().expect("spans")) {
        assert!(text.len() <= 4096, "excerpt over budget: {text}");
    }

    let conversation: Value = reqwest::get(format!("{base}/api/conversations/desktop"))
        .await
        .expect("get conversation")
        .json()
        .await
        .expect("conversation json");
    let linked = conversation["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .any(|message| message.get("traceId").and_then(Value::as_str) == Some(trace_id.as_str()));
    assert!(linked, "assistant message exposes traceId");

    let ok_only: Value = reqwest::get(format!("{base}/api/traces?status=ok"))
        .await
        .expect("filter ok")
        .json()
        .await
        .expect("filter json");
    assert!(ok_only["total"].as_i64().unwrap_or(0) >= 1, "{ok_only}");
    let err_only: Value = reqwest::get(format!("{base}/api/traces?status=error"))
        .await
        .expect("filter error")
        .json()
        .await
        .expect("filter json");
    assert_eq!(err_only["total"], 0, "{err_only}");

    write_artifact(
        "traces.json",
        &json!({"traceId": trace_id, "detail": detail}),
    );
}

#[tokio::test]
async fn credential_values_never_appear_in_excerpts() {
    let secret = "sk-test-trace-secret-ABCDEF1234567890";
    let home = tempfile::tempdir().expect("temp home");
    let mock =
        serve(Router::new().merge(support::responses_mock::routes(post(mock_text_only)))).await;
    let app = support::build_test_app(home.path(), config(&mock), credentials(secret)).await;
    let base = serve(app).await;

    let chat = post_chat(&base, &format!("my key is {secret} please proceed")).await;
    assert_eq!(chat["status"], "completed", "{chat}");

    let list = poll_list(&base, "?conversationId=desktop&limit=10", true).await;
    let trace_id = list["items"][0]["traceId"]
        .as_str()
        .expect("traceId")
        .to_owned();
    let detail: Value = reqwest::get(format!("{base}/api/traces/{trace_id}"))
        .await
        .expect("get trace")
        .json()
        .await
        .expect("trace json");
    let all = excerpts(detail["spans"].as_array().expect("spans")).join("\n");
    assert!(!all.contains(secret), "credential leaked into excerpts");
    assert!(all.contains("[REDACTED"), "redaction marker missing: {all}");

    write_artifact("traces_redaction.json", &json!({"traceId": trace_id}));
}

#[tokio::test]
async fn saturated_span_buffer_never_fails_the_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = serve(
        Router::new()
            .merge(support::responses_mock::routes(post(mock_tool_then_text)))
            .with_state(Arc::new(Mutex::new(0usize))),
    )
    .await;
    let mut config = config(&mock);
    config.tracing.channel_capacity = 1;
    let app = support::build_test_app(home.path(), config, credentials("fixture-only-key")).await;
    let base = serve(app).await;

    let chat = post_chat(&base, "hello under backpressure").await;
    assert_eq!(chat["status"], "completed", "{chat}");

    let list = poll_list(&base, "?conversationId=desktop&limit=10", false).await;
    let trace_id = list["items"][0]["traceId"]
        .as_str()
        .expect("traceId")
        .to_owned();
    let detail: Value = reqwest::get(format!("{base}/api/traces/{trace_id}"))
        .await
        .expect("get trace")
        .json()
        .await
        .expect("trace json");
    assert!(
        !detail["spans"].as_array().expect("spans").is_empty(),
        "{detail}",
    );

    write_artifact("traces_backpressure.json", &json!({"traceId": trace_id}));
}

#[tokio::test]
async fn service_identity_filters_and_details_use_camel_case_wire_contract() {
    let home = tempfile::tempdir().unwrap();
    let (app, state) = support::build_test_app_with_state(
        home.path(),
        AppConfig::default(),
        CredentialsConfig::default(),
    )
    .await;
    let pool = state.pool();
    sqlx::query("INSERT INTO bot_service_identities(account_id,service_key,service_identity_id) VALUES('account','telegram','identity')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO trace_spans(span_id,trace_id,kind,name,status,started_at,created_at) VALUES('root','trace','request','test','ok',?1,?1)")
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO trace_bot_services(trace_id,account_id,service_key,service_identity_id) VALUES('trace','account','telegram','identity')").execute(pool.as_ref()).await.unwrap();
    let base = serve(app).await;
    let list: Value = reqwest::get(format!(
        "{base}/api/traces?serviceKey=telegram&serviceIdentityId=identity"
    ))
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(list["total"], 1);
    let expected =
        json!([{"accountId":"account","serviceKey":"telegram","serviceIdentityId":"identity"}]);
    assert_eq!(list["items"][0]["botServices"], expected);
    let detail: Value = reqwest::get(format!("{base}/api/traces/trace"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["botServices"], expected);
    let no_match: Value = reqwest::get(format!(
        "{base}/api/traces?serviceKey=discord&serviceIdentityId=identity"
    ))
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(no_match["total"], 0);
}
