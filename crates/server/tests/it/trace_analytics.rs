//! Trace analytics: every provider call is one `llm_call` span tagged with its
//! purpose and a prompt-token breakdown, and tool spans record their full result
//! size.
//!
//! Against a mock OpenAI-compatible endpoint that labels every request it serves:
//! - a desktop turn that runs `web_fetch` and compacts yields one span per served
//!   request, each with the matching purpose in the turn's trace;
//! - each span's breakdown parts sum to the reported `prompt_tokens`; a new skill
//!   leaves the static prefix and tool definitions stable; a large tool result
//!   grows `toolResults` and is recorded in full as `resultBytes`;
//! - a mock without usage yields `breakdownScaled: false` and the turn completes.
//!
//! Failure modes this guards:
//! - compaction or `web_fetch` calls reach the provider untraced;
//! - a streamed or plain call records two spans, or none on failure;
//! - the breakdown is scaled when the provider reported nothing;
//! - the excerpt length is recorded instead of the result length.
//!
//! Writes `trace_purposes.json`, `trace_prompt_breakdown.json`, and
//! `trace_breakdown_unscaled.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::text_of;
use crate::support::{
    server::{open_db, wait_until, write_artifact},
    signed::serve,
};

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, http::header, routing::get, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;

const PAGE_HTML: &str =
    "<html><body><main><h1>Release notes</h1><p>Version 7 ships today.</p></main></body></html>";

#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    first_tools: Vec<Value>,
    report_usage: bool,
}

impl Mock {
    fn labels(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for (label, _) in self.requests.lock().unwrap().iter() {
            *out.entry(label.clone()).or_default() += 1;
        }
        out
    }

    fn labelled(&self, label: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn served(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

/// The engine's estimator (chars / 4 per text) applied to the request as received.
fn mock_prompt_tokens(body: &Value) -> u64 {
    let tokens = |text: &str| (text.chars().count() as u64 / 4).max(1);
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let mut total = 4 * messages.len() as u64;
    for message in &messages {
        total += tokens(&text_of(message));
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            let function = &call["function"];
            total += tokens(&format!(
                "{} {}",
                function["name"].as_str().unwrap_or_default(),
                function["arguments"].as_str().unwrap_or_default()
            ));
        }
    }
    for tool in body["tools"].as_array().into_iter().flatten() {
        let function = &tool["function"];
        total += tokens(&format!(
            "{} {} {}",
            function["name"].as_str().unwrap_or_default(),
            function["description"].as_str().unwrap_or_default(),
            function["parameters"]
        ));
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

async fn mock_completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages
        .first()
        .filter(|m| m["role"] == "system" || m["role"] == "developer")
        .map(text_of)
        .unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let has_tools = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let (label, content, tools) = if has_tools {
        let first = mock.labelled("main").is_empty();
        if first && !mock.first_tools.is_empty() {
            ("main", String::new(), mock.first_tools.clone())
        } else {
            ("main", "All done.".to_owned(), Vec::new())
        }
    } else if last_user.starts_with("Summarize the following conversation") {
        ("summary", "- fetched the notes".to_owned(), Vec::new())
    } else if system.contains(include_str!(
        "../../../catalog/prompts/jobs/web-page-system.md"
    )) {
        ("web_fetch", "Version 7 ships today.".to_owned(), Vec::new())
    } else {
        ("other", "ok".to_owned(), Vec::new())
    };
    let prompt_tokens = mock_prompt_tokens(&body);
    mock.requests.lock().unwrap().push((label.to_owned(), body));
    let delta = if tools.is_empty() {
        json!({"choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": tools}, "finish_reason": "tool_calls"}]})
    };
    let mut sse = format!("data: {delta}\n\n");
    if mock.report_usage {
        let usage = json!({
            "choices": [],
            "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": 10, "total_tokens": prompt_tokens + 10},
        });
        sse.push_str(&format!("data: {usage}\n\n"));
    }
    sse.push_str("data: [DONE]\n\n");
    sse
}

/// Serves `/page.html` (summarised by `web_fetch`) and `/big.txt` (returned verbatim).
async fn serve_pages(big_chars: usize) -> String {
    let big = "notes line with plain words\n".repeat(big_chars / 28 + 1);
    let base = serve(
        Router::new()
            .route(
                "/page.html",
                // Long enough that the page is condensed before the bot reads it.
                get(|| async {
                    let more = "<p>Smaller fixes in every part of the app.</p>".repeat(1_000);
                    let page = PAGE_HTML.replace("</main>", &format!("{more}</main>"));
                    ([(header::CONTENT_TYPE, "text/html")], page)
                }),
            )
            .route(
                "/big.txt",
                get(move || {
                    let big = big.clone();
                    async move { ([(header::CONTENT_TYPE, "text/plain")], big) }
                }),
            ),
    )
    .await;
    base.replacen("127.0.0.1", "localhost", 1)
}

async fn start(home: &Path, mock: Mock, configure: impl FnOnce(&mut AppConfig)) -> String {
    let mock_base = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(
                mock_completions,
            )))
            .with_state(mock),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.security.allowed_external_hosts = vec!["localhost".to_owned(), "127.0.0.1".to_owned()];
    // Exercise static-index accounting for sessions without skill discovery.
    config.capabilities.disabled_tools = vec!["skill_search".into(), "skill_load".into()];
    config.profiles = vec![ProviderProfile {
        id: "analytics-mock".to_owned(),
        name: "analytics-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "analytics-mock".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
    });
    configure(&mut config);
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "analytics-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    serve(app).await
}

async fn post_json(base: &str, path: &str, body: Value) -> Value {
    let response = reqwest::Client::new()
        .post(format!("{base}{path}"))
        .json(&body)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .expect("post");
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(status.is_success(), "{path}: {status} {body}");
    body
}

async fn chat(base: &str, message: &str) {
    let reply = post_json(base, "/api/chat", json!({"message": message})).await;
    assert_eq!(reply["status"], "completed", "{reply}");
}

#[derive(Debug, Clone)]
struct Span {
    span_id: String,
    trace_id: String,
    parent: Option<String>,
    kind: String,
    name: String,
    prompt_tokens: Option<i64>,
    output_excerpt: Option<String>,
    attributes: Value,
}

async fn spans(pool: &sqlx::SqlitePool) -> Vec<Span> {
    sqlx::query(
        "SELECT span_id, trace_id, parent_span_id, kind, name, prompt_tokens, output_excerpt, \
         attributes_json FROM trace_spans ORDER BY started_at, rowid",
    )
    .fetch_all(pool)
    .await
    .expect("spans")
    .iter()
    .map(|row| Span {
        span_id: row.get("span_id"),
        trace_id: row.get("trace_id"),
        parent: row.get("parent_span_id"),
        kind: row.get("kind"),
        name: row.get("name"),
        prompt_tokens: row.get("prompt_tokens"),
        output_excerpt: row.get("output_excerpt"),
        attributes: row
            .get::<Option<String>, _>("attributes_json")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default(),
    })
    .collect()
}

async fn llm_spans_when(pool: &sqlx::SqlitePool, served: usize) -> Vec<Span> {
    wait_until("one llm_call span per served request", || async {
        let all = spans(pool).await;
        let llm: Vec<Span> = all.into_iter().filter(|s| s.kind == "llm_call").collect();
        (llm.len() >= served).then_some(llm)
    })
    .await
}

const PARTS: [&str; 8] = [
    "l1Static",
    "l2Slow",
    "l3Fast",
    "toolDefinitions",
    "history",
    "ephemeralContext",
    "toolResults",
    "unattributed",
];

fn part(span: &Span, name: &str) -> i64 {
    let value = &span.attributes["promptBreakdown"][name];
    value
        .as_i64()
        .or_else(|| value["total"].as_i64())
        .unwrap_or_else(|| panic!("breakdown part {name} missing: {:?}", span.attributes))
}

fn assert_sums_to_prompt_tokens(span: &Span) {
    let sum: i64 = PARTS.iter().map(|name| part(span, name)).sum();
    let reported = span.prompt_tokens.expect("prompt tokens");
    assert!(
        (sum - reported).abs() <= PARTS.len() as i64,
        "parts {sum} vs reported {reported}: {:?}",
        span.attributes
    );
    assert_eq!(
        span.attributes["breakdownScaled"], true,
        "{:?}",
        span.attributes
    );
}

#[tokio::test]
async fn every_provider_call_in_a_turn_is_one_span_with_its_purpose() {
    let home = tempfile::tempdir().expect("temp home");
    let pages = serve_pages(40_000).await;
    let mock = Mock {
        first_tools: vec![
            tool_call(0, "web_fetch", json!({"url": format!("{pages}/page.html")})),
            tool_call(1, "web_fetch", json!({"url": format!("{pages}/big.txt")})),
        ],
        report_usage: true,
        ..Default::default()
    };
    let base = start(home.path(), mock.clone(), |config| {
        config.agent.max_context_tokens = Some(12_000);
    })
    .await;

    chat(&base, "Read the release notes and the big notes file.").await;

    let pool = open_db(home.path()).await;
    let labels = mock.labels();
    for label in ["main", "web_fetch", "summary"] {
        assert!(labels.get(label).is_some_and(|n| *n > 0), "{labels:?}");
    }
    let llm = llm_spans_when(&pool, mock.served()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let all = spans(&pool).await;
    let llm_now: Vec<&Span> = all.iter().filter(|s| s.kind == "llm_call").collect();
    assert_eq!(llm_now.len(), mock.served(), "{labels:?}");
    assert_eq!(llm.len(), llm_now.len());

    let mut purposes: BTreeMap<String, usize> = BTreeMap::new();
    for span in &llm_now {
        let purpose = span.attributes["purpose"].as_str().unwrap_or("missing");
        *purposes.entry(purpose.to_owned()).or_default() += 1;
    }
    let expected: BTreeMap<String, usize> = [
        ("chat", 1),
        ("tool_loop", labels["main"] - 1),
        ("web_fetch", labels["web_fetch"]),
        ("compaction", labels["summary"]),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(k, n)| (k.to_owned(), n))
    .collect();
    assert_eq!(purposes, expected, "{labels:?}");

    let roots: Vec<&Span> = all.iter().filter(|s| s.parent.is_none()).collect();
    let root = roots.iter().copied().next().expect("turn root");
    for span in &llm_now {
        let parent = roots
            .iter()
            .copied()
            .find(|candidate| candidate.trace_id == span.trace_id)
            .expect("llm trace root");
        assert_eq!(
            span.parent.as_deref(),
            Some(parent.span_id.as_str()),
            "{span:?}"
        );
        assert_eq!(span.trace_id, root.trace_id, "{span:?}");
    }

    let fetches: Vec<&Span> = all
        .iter()
        .filter(|s| s.kind == "tool_call" && s.name == "web_fetch")
        .collect();
    assert_eq!(fetches.len(), 2, "{fetches:#?}");
    let big = fetches
        .iter()
        .max_by_key(|s| s.attributes["resultBytes"].as_i64())
        .unwrap();
    let result_bytes = big.attributes["resultBytes"].as_i64().unwrap();
    let excerpt = big.output_excerpt.clone().unwrap_or_default();
    assert!(result_bytes > 40_000, "{:?}", big.attributes);
    assert!(
        excerpt.len() < 4_200,
        "excerpt not truncated: {}",
        excerpt.len()
    );
    assert_eq!(
        big.attributes["resultTokens"].as_i64().unwrap(),
        result_bytes / 4,
        "{:?}",
        big.attributes
    );

    write_artifact(
        "trace_purposes.json",
        &json!({
            "mockRequests": labels,
            "spanPurposes": purposes,
            "rootTraceId": root.trace_id,
            "largeFetch": big.attributes,
        }),
    );
}

#[tokio::test]
async fn prompt_breakdown_sums_to_reported_tokens_and_tracks_changes() {
    let home = tempfile::tempdir().expect("temp home");
    let pages = serve_pages(20_000).await;
    let mock = Mock {
        first_tools: vec![tool_call(
            0,
            "web_fetch",
            json!({"url": format!("{pages}/big.txt")}),
        )],
        report_usage: true,
        ..Default::default()
    };
    let base = start(home.path(), mock.clone(), |_| {}).await;
    let pool = open_db(home.path()).await;

    chat(&base, "Fetch the notes file.").await;
    let turn_one = llm_spans_when(&pool, 2).await;
    let (chat_one, loop_one) = (&turn_one[0], &turn_one[1]);
    assert_eq!(chat_one.attributes["purpose"], "chat");
    assert_eq!(loop_one.attributes["purpose"], "tool_loop");
    for (span, request) in [chat_one, loop_one].into_iter().zip(mock.labelled("main")) {
        assert_sums_to_prompt_tokens(span);
        let mut sent: Vec<&str> = request["tools"]
            .as_array()
            .expect("sent tools")
            .iter()
            .map(|tool| tool["function"]["name"].as_str().expect("tool name"))
            .collect();
        let mut recorded: Vec<&str> = span.attributes["promptBreakdown"]["toolDefinitions"]
            ["loaded"]
            .as_array()
            .expect("complete sent-tool inventory")
            .iter()
            .map(|tool| tool["name"].as_str().expect("recorded tool name"))
            .collect();
        sent.sort_unstable();
        recorded.sort_unstable();
        assert_eq!(
            recorded, sent,
            "trace must record every tool sent to the provider"
        );
    }
    assert_eq!(
        part(chat_one, "toolResults"),
        0,
        "{:?}",
        chat_one.attributes
    );
    assert!(
        part(loop_one, "toolResults") > 4_000,
        "{:?}",
        loop_one.attributes
    );

    let tool_content = mock.labelled("main")[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool")
        .map(text_of)
        .expect("tool message sent");
    let fetch = spans(&pool)
        .await
        .into_iter()
        .find(|s| s.kind == "tool_call")
        .expect("tool span");
    assert_eq!(
        fetch.attributes["resultBytes"].as_u64().unwrap() as usize,
        tool_content.len(),
        "{:?}",
        fetch.attributes
    );
    assert!(fetch.output_excerpt.unwrap_or_default().len() < tool_content.len());

    post_json(
        &base,
        "/api/skills",
        json!({
            "name": "breakdown-probe",
            "description": "An unselected skill",
            "instructions": "Probe.",
        }),
    )
    .await;
    post_json(&base, "/api/conversations/desktop/reset", json!({})).await;
    chat(&base, "Say hello.").await;
    let turn_two = llm_spans_when(&pool, 3).await;
    let chat_two = &turn_two[2];
    assert_eq!(chat_two.attributes["purpose"], "chat");
    assert_sums_to_prompt_tokens(chat_two);
    let schema_tokens = part(chat_two, "toolDefinitions");
    assert!(
        (1..=2800).contains(&schema_tokens),
        "Desktop core schemas: {schema_tokens}"
    );
    assert_eq!(part(chat_one, "skillIndex"), 0);
    assert_eq!(part(chat_two, "skillIndex"), 0);
    assert_eq!(part(chat_two, "l1Static"), part(chat_one, "l1Static"));
    assert_eq!(
        chat_two.attributes["prefixDigest"],
        chat_one.attributes["prefixDigest"]
    );
    let (tools_one, tools_two) = (
        part(chat_one, "toolDefinitions"),
        part(chat_two, "toolDefinitions"),
    );
    assert!(
        (tools_one - tools_two).abs() * 100 <= tools_one,
        "tool definitions moved: {tools_one} -> {tools_two}"
    );

    write_artifact(
        "trace_prompt_breakdown.json",
        &json!({
            "turnOne": [chat_one.attributes, loop_one.attributes],
            "toolResult": {"bytes": tool_content.len(), "span": fetch.attributes},
            "afterSkill": chat_two.attributes,
        }),
    );
}

#[tokio::test]
async fn missing_usage_keeps_the_raw_breakdown() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Mock::default();
    let base = start(home.path(), mock.clone(), |_| {}).await;

    chat(&base, "Hello without usage.").await;

    let pool = open_db(home.path()).await;
    let llm = llm_spans_when(&pool, mock.served()).await;
    assert_eq!(llm.len(), 1, "{llm:#?}");
    let span = &llm[0];
    assert_eq!(span.attributes["purpose"], "chat");
    assert_eq!(
        span.attributes["breakdownScaled"], false,
        "{:?}",
        span.attributes
    );
    assert!(part(span, "l1Static") > 0, "{:?}", span.attributes);

    write_artifact(
        "trace_breakdown_unscaled.json",
        &json!({"span": span.attributes}),
    );
}
