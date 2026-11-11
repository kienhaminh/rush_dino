//! Caching and safety show up in traces and metrics. Against a mock
//! OpenAI-compatible provider that reports cached prompt tokens:
//! - desktop turns in one Epoch, a tool-call iteration included, record that
//!   Epoch and one prompt-prefix digest on every `llm_call` Span, without
//!   `cache_prefix_changed`;
//! - a prefix forced to change under the same Epoch id records
//!   `cache_prefix_changed` with the previous digest;
//! - a kill-switch engage and release each produce a `control` Span with its
//!   reason;
//! - `/api/metrics` returns the cache hit rate per Agent and per model from the
//!   mock usage: the main conversation at 80%.
//!
//! Writes the evidence to `$CARGO_TARGET_TMPDIR/trace_cache_control.json`.
//!
//! Failure modes this guards:
//! - `llm_call` Spans leave `epochId` empty, or record a different Epoch than
//!   the conversation is bound to;
//! - the digest hashes volatile parts (history, per-turn context), so every
//!   call looks changed;
//! - the no-tools wrap-up or a tool-call iteration raises a false warning;
//! - the digest is derived from the Epoch, so a real prefix change under the
//!   same Epoch goes unnoticed;
//! - a kill-switch change records no Span, or records one when unchanged;
//! - the hit rate mixes agents, counts prompt tokens twice, or divides by calls.
use crate::support;

use std::{path::Path, time::Duration};

use axum::{Json, Router, routing::post};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, LimitsConfig, ProfileSecrets, Provider, ProviderProfile},
};
use serde_json::{Value, json};
use support::{
    signed::{Signed, serve},
    text_of,
};

// This fixture speaks Chat Completions; Responses streaming has separate coverage.
const MODEL: &str = "gpt-6.1-terra";
const SECRET: &str = "trace-cache-control-secret";

async fn mock_completions(Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();

    let (content, tool) = if last["role"] == "tool" {
        ("Workflows listed.".to_owned(), None)
    } else if last_user.contains("list workflows") {
        (String::new(), Some(json!({"action": "list"})))
    } else {
        ("Noted.".to_owned(), None)
    };
    let delta = match tool {
        None => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
        }),
        Some(arguments) => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
                "function": {"name": "workflow", "arguments": arguments.to_string()},
            }]}, "finish_reason": "tool_calls"}],
        }),
    };
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {
            "prompt_tokens": 1000, "completion_tokens": 10, "total_tokens": 1010,
            "prompt_tokens_details": {"cached_tokens": 800},
        },
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn start(home: &Path) -> Signed {
    let mock = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(
                mock_completions,
            )))
            .fallback(
                |method: axum::http::Method, uri: axum::http::Uri| async move {
                    (
                        axum::http::StatusCode::NOT_FOUND,
                        format!("unexpected mock provider request: {method} {uri}"),
                    )
                },
            ),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "cache-mock".to_owned(),
        name: "cache-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "cache-mock".to_owned(),
        model: MODEL.to_owned(),
    });
    config.limits = LimitsConfig::default();
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "cache-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    Signed::new(serve(app).await, SECRET)
}

/// Every stored Span, oldest first.
async fn spans(api: &Signed) -> Vec<Value> {
    let roots = api.get("/api/traces?limit=200").await;
    let mut out = Vec::new();
    for root in roots["items"].as_array().expect("trace items") {
        let trace = root["traceId"].as_str().expect("trace id");
        let detail = api.get(&format!("/api/traces/{trace}")).await;
        out.extend(detail["spans"].as_array().cloned().unwrap_or_default());
    }
    out.sort_by(|a, b| {
        a["startedAt"]
            .as_str()
            .cmp(&b["startedAt"].as_str())
            .then(a["spanId"].as_str().cmp(&b["spanId"].as_str()))
    });
    out
}

/// Polls until `count` Spans match `filter`; Spans are written asynchronously.
async fn wait_for(api: &Signed, count: usize, filter: impl Fn(&Value) -> bool) -> Vec<Value> {
    for _ in 0..100 {
        let matched: Vec<Value> = spans(api).await.into_iter().filter(&filter).collect();
        if matched.len() >= count {
            return matched;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("fewer than {count} matching spans");
}

fn desktop_calls(span: &Value) -> bool {
    span["kind"] == "llm_call" && span["conversationId"] == "desktop"
}

fn control(span: &Value, name: &str) -> bool {
    span["kind"] == "control" && span["name"] == name
}

async fn force_prefix_change(home: &Path, epoch: &str) {
    let db = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open database");
    let changed = sqlx::query(
        "UPDATE prompt_epochs SET layers_json = \
         json_set(layers_json, '$.l3_fast', json_extract(layers_json, '$.l3_fast') || ' FORCED_PREFIX_CHANGE') \
         WHERE id = ?",
    )
    .bind(epoch)
    .execute(&db)
    .await
    .expect("rewrite epoch layers")
    .rows_affected();
    assert_eq!(changed, 1, "epoch {epoch} not found");
    db.close().await;
}

async fn run(home: &Path) -> Value {
    let api = start(home).await;

    api.turn("desktop", "list workflows").await;
    api.turn("desktop", "hello").await;
    let epoch = api.get("/api/conversations/desktop").await["epochId"]
        .as_str()
        .expect("bound epoch")
        .to_owned();
    let stable = wait_for(&api, 3, desktop_calls).await;
    assert_eq!(stable.len(), 3, "tool call, its follow-up, one more turn");
    let selected = &stable[0];
    let context_path = format!(
        "/api/traces/{}/spans/{}/context",
        selected["traceId"].as_str().unwrap(),
        selected["spanId"].as_str().unwrap()
    );
    let context = api.get(&context_path).await;
    assert!(
        context["sections"]
            .as_array()
            .is_some_and(
                |sections| sections.iter().any(|section| section["label"] == "Messages"
                    && section["content"]
                        .as_str()
                        .is_some_and(|text| text.contains("list workflows")))
            )
    );
    let digest = stable[0]["attributes"]["prefixDigest"]
        .as_str()
        .expect("prefix digest")
        .to_owned();
    for span in &stable {
        assert_eq!(span["epochId"], epoch.as_str(), "{span}");
        assert_eq!(
            span["attributes"]["prefixDigest"],
            digest.as_str(),
            "{span}"
        );
        assert!(
            span["attributes"].get("cache_prefix_changed").is_none(),
            "{span}"
        );
    }
    let turn_roots = wait_for(&api, 2, |s| {
        s["kind"] == "request" && s["conversationId"] == "desktop" && s["epochId"] == epoch.as_str()
    })
    .await;
    assert_eq!(turn_roots.len(), 2, "{turn_roots:?}");

    force_prefix_change(home, &epoch).await;
    api.turn("desktop", "hello after the change").await;
    let changed = wait_for(&api, 4, desktop_calls).await;
    let forced = changed.last().expect("forced call");
    assert_eq!(forced["epochId"], epoch.as_str(), "{forced}");
    assert_ne!(
        forced["attributes"]["prefixDigest"],
        digest.as_str(),
        "{forced}"
    );
    assert_eq!(
        forced["attributes"]["cache_prefix_changed"], true,
        "{forced}"
    );
    assert_eq!(
        forced["attributes"]["previousPrefixDigest"],
        digest.as_str(),
        "{forced}"
    );

    let metrics = api.get("/api/metrics?range=24h").await;
    let cache = &metrics["cache"];
    let agents = cache["agents"].as_array().expect("cache agents");
    let rate_of = |agent: Value| {
        agents
            .iter()
            .find(|entry| entry["agentId"] == agent)
            .unwrap_or_else(|| panic!("no cache entry for {agent}: {cache}"))
            .clone()
    };
    let main = rate_of(Value::Null);
    assert_eq!(agents.len(), 1, "{cache}");
    assert_eq!(main["hitRate"], 0.8, "{main}");
    assert_eq!(
        main["calls"].as_i64().unwrap() * 800,
        main["cacheReadTokens"].as_i64().unwrap(),
        "{main}"
    );
    let model = &cache["models"][0];
    assert_eq!(model["model"], MODEL, "{cache}");
    assert_eq!(
        model["calls"].as_i64().unwrap(),
        main["calls"].as_i64().unwrap(),
        "{cache}"
    );

    let set = |engaged: bool| {
        api.send(
            reqwest::Method::POST,
            "/api/system/kill-switch",
            json!({"engaged": engaged, "source": "desktop"}),
        )
    };
    set(true).await;
    set(true).await;
    set(false).await;
    let engaged = wait_for(&api, 1, |s| control(s, "kill_switch_engaged")).await;
    let released = wait_for(&api, 1, |s| control(s, "kill_switch_released")).await;
    assert_eq!(engaged.len(), 1, "an unchanged engage recorded again");
    for (span, state) in [(&engaged[0], true), (&released[0], false)] {
        assert_eq!(span["attributes"]["reason"], "kill_switch", "{span}");
        assert_eq!(span["attributes"]["engaged"], state, "{span}");
        assert_eq!(span["attributes"]["actor"], "operator:desktop", "{span}");
    }

    json!({
        "epochId": epoch,
        "stablePrefix": {"digest": digest, "calls": stable.len()},
        "forcedChange": forced["attributes"],
        "cacheMetrics": cache,
        "killSwitch": {"engaged": engaged[0], "released": released[0]},
    })
}

#[tokio::test]
async fn spans_record_epoch_prefix_and_control_events_and_metrics_expose_cache_hit_rate() {
    let home = tempfile::tempdir().expect("temp home");
    let artifact = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("trace_cache_control.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
