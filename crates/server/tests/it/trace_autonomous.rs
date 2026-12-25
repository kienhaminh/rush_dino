//! P1-A2 traces for autonomous work.
//!
//! - A delegation is a child span of the delegating turn, with the
//!   delegate's LLM call under it.
//!
//! Writes `trace_delegation.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{server::write_artifact, signed, signed::serve};

use std::{path::Path, time::Duration};

use axum::{
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

pub(crate) const SECRET: &str = "trace-autonomous-secret";

pub(crate) use crate::support::text_of;

pub(crate) fn sse(delta: Value) -> Response {
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 900, "completion_tokens": 40, "total_tokens": 940},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

pub(crate) fn text(content: &str) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
    }))
}

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if system.contains("You scout facts for the team.") {
        return text("scouted: three facts");
    }
    if last["role"] == "tool" {
        return text("Message sent.");
    }
    if last_user.contains("message scout please") {
        return tool_call(
            "message_bot",
            json!({"to": "scout", "content": "Find three facts"}),
        );
    }
    text("done")
}

pub(crate) fn tool_call(name: &str, arguments: Value) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{name}"), "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()},
        }]}, "finish_reason": "tool_calls"}],
    }))
}

pub(crate) async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header(
            "authorization",
            signed::authorization(SECRET, "GET", &signed::path_of(&url), b""),
        )
        .send()
        .await
        .expect("GET");
    assert!(
        response.status().is_success(),
        "GET {url}: {}",
        response.status()
    );
    response.json().await.expect("JSON body")
}

pub(crate) async fn post_json(client: &reqwest::Client, url: String, body: Value) -> Value {
    let bytes = serde_json::to_vec(&body).expect("serialize body");
    let response = client
        .post(&url)
        .header("content-type", "application/json")
        .header(
            "authorization",
            signed::authorization(SECRET, "POST", &signed::path_of(&url), &bytes),
        )
        .body(bytes)
        .send()
        .await
        .expect("POST");
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(status.is_success(), "{url}: {status} {body}");
    body
}

pub(crate) async fn turn(base: &str, message: &str) {
    signed::Signed::new(base.to_owned(), SECRET)
        .turn("desktop", message)
        .await;
}

async fn start_app(home: &Path) -> String {
    start_app_configured(
        home,
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
        |_| {},
    )
    .await
}

pub(crate) async fn start_app_with(home: &Path, mock: Router) -> String {
    start_app_configured(home, mock, |_| {}).await
}

async fn start_app_configured(
    home: &Path,
    mock: Router,
    configure: impl FnOnce(&mut AppConfig),
) -> String {
    let mock = serve(mock).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "trace-mock".to_owned(),
        name: "trace-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "trace-mock".to_owned(),
        model: "gpt-4o".to_owned(),
    });
    configure(&mut config);
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "trace-mock".to_owned(),
        ProfileSecrets {
            api_key: None,
            access_token: Some("test-key".to_owned()),
            refresh_token: None,
            token_expires_at: None,
        },
    );
    serve(support::build_test_app(home, config, credentials).await).await
}

pub(crate) fn children_of(node: &Value) -> Vec<&Value> {
    node["children"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

/// These inbox turns produce a reply. The runtime can project a completed status
/// before the trace writer persists the final excerpt and preceding child spans.
pub(crate) async fn settled_inbox_trace(
    client: &reqwest::Client,
    base: &str,
    agent_id: &str,
) -> (Value, Value) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                client,
                format!("{base}/api/traces?agentId={agent_id}&limit=10"),
            )
            .await;
            let items = list["items"].as_array().cloned().unwrap_or_default();
            if let Some(root) = items.first() {
                if root["status"] != "running" {
                    assert_eq!(items.len(), 1, "one root: {list}");
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    let tree = get(client, format!("{base}/api/traces/{trace_id}")).await;
                    let span = &tree["root"]["span"];
                    if span["status"] != "ok" || !span["outputExcerpt"].is_null() {
                        return (list, tree);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("inbox trace receives its final output")
}

#[tokio::test]
async fn message_agent_links_main_turn_and_inbox_trace() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    let scout = post_json(
        &client,
        format!("{base}/api/bots"),
        json!({
            "name": "scout",
            "description": "Finds facts",
            "systemPrompt": "You scout facts for the team.",
            "inboxEnabled": true,
            "greet": false
        }),
    )
    .await;

    let scout_id = scout["id"].as_str().expect("created bot UUID").to_owned();
    let main = get(&client, format!("{base}/api/bots/main")).await;
    let main_id = main["id"].as_str().expect("Main UUID");
    turn(&base, "message scout please").await;

    let tree = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?conversationId=desktop&limit=10"),
            )
            .await;
            for item in list["items"].as_array().into_iter().flatten() {
                if item["status"] != "running" {
                    let trace_id = item["traceId"].as_str().expect("traceId");
                    let tree = get(&client, format!("{base}/api/traces/{trace_id}")).await;
                    if tree["root"]["span"]["outputExcerpt"] == "Message sent." {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("turn trace closes");

    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "request", "{root}");
    assert_eq!(root["span"]["agentId"], main_id, "{root}");
    let children = children_of(root);
    assert!(
        children
            .iter()
            .any(|child| child["span"]["kind"] == "tool_call"
                && child["span"]["name"] == "message_bot"),
        "{root}"
    );

    let (_, scout_tree) = settled_inbox_trace(&client, &base, &scout_id).await;
    let scout_root = &scout_tree["root"];
    assert_eq!(scout_root["span"]["name"], "inbox: scout", "{scout_root}");
    assert_eq!(scout_root["span"]["agentId"], scout_id, "{scout_root}");
    assert_eq!(scout_root["span"]["status"], "ok", "{scout_root}");
    assert_eq!(scout_root["span"]["inputExcerpt"], "Find three facts");
    let scout_calls = children_of(scout_root);
    assert_eq!(scout_calls.len(), 1, "{scout_root}");
    assert_eq!(scout_calls[0]["span"]["kind"], "llm_call");
    assert_eq!(scout_calls[0]["span"]["agentId"], scout_id);
    assert_eq!(
        scout_calls[0]["span"]["outputExcerpt"],
        "scouted: three facts"
    );

    write_artifact(
        "trace_message_agent.json",
        &json!({"mainTrace": tree, "scoutTrace": scout_tree}),
    );
}
