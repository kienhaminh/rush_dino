//! Token bottleneck rankings through `GET /api/metrics/bottlenecks`.
//!
//! Against a mock OpenAI-compatible endpoint:
//! - a turn that reads one skill's `SKILL.md` and fetches a large page ranks
//!   `web_fetch` first among tools and that skill first among skills, with
//!   result, carried, read and index-entry tokens equal to what the spans and
//!   the Epoch recorded;
//! - a prefix forced to change under the same Epoch shows up under cache
//!   breaks with the conversation id;
//! - every ranked item links to a trace the trace API opens.
//!
//! Failure modes this guards:
//! - a tool's result counted without the later calls that re-send it;
//! - skill reads missed because the path is nested or absolute;
//! - the skills section losing its correlation note;
//! - cache breaks reported without their conversation;
//! - ranked items without a trace id, or with one the trace API cannot open.
//!
//! Writes `metrics_bottlenecks.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{
    server::{open_db, wait_until, write_artifact},
    signed::{serve, Signed},
};

use std::{path::Path, time::Duration};

use axum::{http::header, routing::get, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;

const MODEL: &str = "gpt-4.1-mini";
const SKILL: &str = "release-notes";
const SKILL_DESCRIPTION: &str = "Summarise release notes into a changelog entry";
const BIG_CHARS: usize = 40_000;

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn estimated_prompt_tokens(body: &Value) -> u64 {
    let tokens = |text: &str| (text.chars().count() as u64 / 4).max(1);
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let mut total = 4 * messages.len() as u64;
    for message in &messages {
        total += tokens(&text_of(message));
    }
    for tool in body["tools"].as_array().into_iter().flatten() {
        total += tokens(&tool["function"].to_string());
    }
    total
}

fn tool_call(index: usize, name: &str, arguments: Value) -> Value {
    json!({
        "index": index,
        "id": format!("call_{index}_{}", uuid::Uuid::new_v4().simple()),
        "type": "function",
        "function": {"name": name, "arguments": arguments.to_string()},
    })
}

async fn mock_completions(
    axum::extract::State(pages): axum::extract::State<String>,
    Json(body): Json<Value>,
) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let has_tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    let delta = if has_tools && last["role"] == "user" && last_user.contains("release") {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [
            tool_call(0, "read", json!({"path": format!("skills/{SKILL}/SKILL.md")})),
            tool_call(1, "web_fetch", json!({"url": format!("{pages}/big.txt")})),
        ]}, "finish_reason": "tool_calls"}]})
    } else if has_tools {
        json!({"choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"content": "{\"triples\": []}"}, "finish_reason": "stop"}]})
    };
    let prompt = estimated_prompt_tokens(&body);
    let usage = json!({
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 10, "total_tokens": prompt + 10},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn serve_pages() -> String {
    let big = "release line with plain words\n".repeat(BIG_CHARS / 30 + 1);
    let base = serve(Router::new().route(
        "/big.txt",
        get(move || {
            let big = big.clone();
            async move { ([(header::CONTENT_TYPE, "text/plain")], big) }
        }),
    ))
    .await;
    base.replacen("127.0.0.1", "localhost", 1)
}

async fn start(home: &Path) -> Signed {
    let pages = serve_pages().await;
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(pages),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    // Exercise static-index accounting for sessions without skill discovery.
    config.capabilities.disabled_tools = vec!["skill_search".into(), "skill_load".into()];
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: MODEL.to_owned(),
        base_url: Some(format!("{mock}/v1")),
    }];
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    Signed::new(serve(app).await, "unused")
}

struct ToolSpan {
    trace_id: String,
    name: String,
    result_tokens: i64,
    result_bytes: i64,
}

async fn tool_spans(pool: &sqlx::SqlitePool) -> Vec<ToolSpan> {
    sqlx::query(
        "SELECT trace_id, name, attributes_json FROM trace_spans WHERE kind = 'tool_call' \
         ORDER BY started_at, rowid",
    )
    .fetch_all(pool)
    .await
    .expect("tool spans")
    .iter()
    .map(|row| {
        let attributes: Value = row
            .get::<Option<String>, _>("attributes_json")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        ToolSpan {
            trace_id: row.get("trace_id"),
            name: row.get("name"),
            result_tokens: attributes["resultTokens"].as_i64().unwrap_or(0),
            result_bytes: attributes["resultBytes"].as_i64().unwrap_or(0),
        }
    })
    .collect()
}

async fn turn_calls(pool: &sqlx::SqlitePool, trace: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM trace_spans WHERE kind = 'llm_call' AND trace_id = ?1 \
         AND json_extract(attributes_json, '$.purpose') IN ('chat', 'tool_loop')",
    )
    .bind(trace)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn force_prefix_change(pool: &sqlx::SqlitePool, epoch: &str) {
    let changed = sqlx::query(
        "UPDATE prompt_epochs SET layers_json = \
         json_set(layers_json, '$.l3_fast', json_extract(layers_json, '$.l3_fast') || ' FORCED_PREFIX_CHANGE') \
         WHERE id = ?",
    )
    .bind(epoch)
    .execute(pool)
    .await
    .expect("rewrite epoch layers")
    .rows_affected();
    assert_eq!(changed, 1, "epoch {epoch} not found");
}

fn estimate(text: &str) -> i64 {
    (text.chars().count() as i64 / 4).max(1)
}

fn item<'a>(section: &'a Value, key: &str, value: &str) -> &'a Value {
    section
        .as_array()
        .unwrap_or_else(|| panic!("not a section: {section}"))
        .iter()
        .find(|item| item[key] == value)
        .unwrap_or_else(|| panic!("no {key}={value} in {section}"))
}

#[tokio::test]
async fn a_turn_that_reads_a_skill_and_fetches_a_large_page_ranks_both_first() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path()).await;
    let pool = open_db(home.path()).await;
    api.post(
        "/api/skills",
        json!({
            "name": SKILL,
            "description": SKILL_DESCRIPTION,
            "instructions": "Collect every release line into one changelog entry.\n".repeat(60),
        }),
    )
    .await;
    assert!(home
        .path()
        .join("skills")
        .join(SKILL)
        .join("SKILL.md")
        .exists());

    api.turn("desktop", "Summarise the release notes.").await;
    let tools = wait_until("read and web_fetch spans", || async {
        let spans = tool_spans(&pool).await;
        (spans.len() >= 2).then_some(spans)
    })
    .await;
    let read = tools.iter().find(|s| s.name == "read").expect("read span");
    let fetch = tools
        .iter()
        .find(|s| s.name == "web_fetch")
        .expect("web_fetch span");
    assert!(
        fetch.result_bytes >= BIG_CHARS as i64,
        "{}",
        fetch.result_bytes
    );
    let later_calls = wait_until("the answer's llm span", || async {
        let calls = turn_calls(&pool, &fetch.trace_id).await;
        (calls >= 2).then_some(calls - 1)
    })
    .await;
    assert_eq!(later_calls, 1, "one answer after the tools");

    let epoch = api.get("/api/conversations/desktop").await["epochId"]
        .as_str()
        .expect("bound epoch")
        .to_owned();
    tokio::time::sleep(Duration::from_millis(300)).await;
    force_prefix_change(&pool, &epoch).await;
    api.turn("desktop", "Anything else?").await;
    wait_until("the forced prefix change", || async {
        let found: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM trace_spans WHERE json_extract(attributes_json, '$.cache_prefix_changed') = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        (found > 0).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let ranked = api.get("/api/metrics/bottlenecks").await;

    let top_tool = &ranked["tools"][0];
    assert_eq!(top_tool["name"], "web_fetch", "{ranked}");
    assert_eq!(top_tool["calls"], 1);
    assert_eq!(top_tool["resultTokens"], fetch.result_tokens);
    assert_eq!(top_tool["carriedTokens"], fetch.result_tokens * later_calls);
    assert_eq!(top_tool["traceIds"][0], fetch.trace_id.as_str());

    let skills = &ranked["skills"];
    assert!(skills["note"]
        .as_str()
        .unwrap()
        .starts_with("Correlation, not cause"));
    let top_skill = &skills["items"][0];
    assert_eq!(top_skill["name"], SKILL, "{skills}");
    assert_eq!(top_skill["reads"], 1);
    assert_eq!(
        top_skill["readTokens"],
        read.result_tokens * (1 + later_calls)
    );
    assert_eq!(
        top_skill["indexEntryTokens"],
        estimate(&format!("- {SKILL}: {SKILL_DESCRIPTION}"))
    );
    assert_eq!(top_skill["turnsWithRead"], 1);
    assert_eq!(top_skill["turnsWithoutRead"], 1);
    assert!(
        top_skill["meanTurnTokensWithRead"].as_f64().unwrap()
            > top_skill["meanTurnTokensWithoutRead"].as_f64().unwrap()
    );

    let parts = ranked["promptParts"].as_array().unwrap();
    assert!(!parts.is_empty());
    let skill_index = item(&ranked["promptParts"], "part", "skillIndex");
    assert_eq!(skill_index["within"], "l2Slow");

    let breaks = item(&ranked["cacheBreaks"], "conversationId", "desktop");
    assert_eq!(breaks["breaks"], 1, "{ranked}");

    let top_loop = &ranked["loops"][0];
    assert_eq!(top_loop["traceId"], fetch.trace_id.as_str());
    assert_eq!(top_loop["toolCalls"], 2);

    let mut opened = Vec::new();
    for section in ["promptParts", "tools", "cacheBreaks"] {
        for entry in ranked[section].as_array().unwrap() {
            let traces = entry["traceIds"].as_array().expect("trace ids");
            assert!(!traces.is_empty(), "{section}: {entry}");
            opened.push(traces[0].clone());
        }
    }
    for entry in ranked["skills"]["items"].as_array().unwrap() {
        let traces = entry["traceIds"].as_array().expect("trace ids");
        assert!(!traces.is_empty(), "skills: {entry}");
        opened.push(traces[0].clone());
    }
    for entry in ranked["loops"].as_array().unwrap() {
        opened.push(entry["traceId"].clone());
    }
    opened.sort_by_key(|trace| trace.to_string());
    opened.dedup();
    for trace in &opened {
        let trace = trace.as_str().expect("trace id");
        let detail = api.get(&format!("/api/traces/{trace}")).await;
        assert_eq!(detail["traceId"], trace);
    }

    let (status, _) = api
        .call(
            reqwest::Method::GET,
            "/api/metrics/bottlenecks?from=not-a-date",
            None,
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
    let filtered = api
        .get("/api/metrics/bottlenecks?model=no-such-model")
        .await;
    assert_eq!(filtered["tools"], json!([]));
    assert_eq!(filtered["loops"], json!([]));

    write_artifact(
        "metrics_bottlenecks.json",
        &json!({"bottlenecks": ranked, "openedTraces": opened}),
    );
}
