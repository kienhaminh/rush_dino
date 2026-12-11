//! Failure cases: purpose scores hide technical failures, successful but
//! irrelevant calls look good, judging blocks the turn, secrets escape in
//! excerpts or Jev payloads, or missing Jev leaves a false verdict.

use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_agent::{
    jev::JevClient,
    react_loop::run_react_loop,
    tool_call_metrics::ToolCallMetricsStore,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    AgentConfig,
};
use rushdino_common::{
    db,
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{types::ProviderConfig, ProviderService};
use serde_json::{json, Value};
use sqlx::Row;
use tokio::net::TcpListener;

const SECRET: &str = "redact-me-92";

struct FixtureTool {
    name: &'static str,
    description: &'static str,
    fail: bool,
}

#[async_trait]
impl Tool for FixtureTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        self.description
    }

    fn parameters(&self) -> Value {
        json!({"type":"object", "properties":{"note":{"type":"string"}}})
    }

    async fn execute_with_context(
        &self,
        _ctx: &rushdino_agent::ToolContext,
        arguments: Value,
    ) -> Result<String> {
        if self.fail {
            return Err(AppError::Provider(
                "controlled execution failure".to_owned(),
            ));
        }
        Ok(json!({"forecast":"sunny", "echo":arguments}).to_string())
    }
}

#[derive(Clone)]
struct JevFixture {
    requests: Arc<Mutex<Vec<Value>>>,
    release: Arc<tokio::sync::Notify>,
    hold_first: bool,
    reply: Arc<Mutex<JevReply>>,
}

#[derive(Clone, Copy)]
enum JevReply {
    Scores,
    HttpError,
    Malformed,
}

async fn judge(State(fixture): State<JevFixture>, Json(request): Json<Value>) -> Response {
    fixture.requests.lock().unwrap().push(request.clone());
    let request_count = fixture.requests.lock().unwrap().len();
    if fixture.hold_first && request_count == 1 {
        fixture.release.notified().await;
    }
    let reply = *fixture.reply.lock().unwrap();
    match reply {
        JevReply::HttpError => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error":"fixture"})),
            )
                .into_response()
        }
        JevReply::Malformed => {
            return Json(json!({"model":"jev-latest", "answers":{}})).into_response()
        }
        JevReply::Scores => {}
    }
    let mut answers = serde_json::Map::new();
    for key in request["questions"].as_object().unwrap().keys() {
        let score = match (request["state"]["tool"].as_str(), key.as_str()) {
            (Some("irrelevant_weather"), "relevance") => 0.08,
            (Some("irrelevant_weather"), "usefulness") => 0.04,
            (Some("calculate"), "relevance") => 0.91,
            (Some("calculate"), "usefulness") => 0.72,
            (_, "arguments") => 0.92,
            _ => 0.5,
        };
        answers.insert(key.clone(), json!({"type":"noul", "noul":score}));
    }
    Json(json!({"model":"jev-latest", "answers":answers})).into_response()
}

async fn serve_jev(fixture: JevFixture) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1/systemone", post(judge))
                .with_state(fixture),
        )
        .await
        .unwrap();
    });
    (format!("http://{address}/v1/systemone"), task)
}

#[derive(Clone)]
struct ProviderFixture {
    count: Arc<AtomicUsize>,
    tool_calls: Arc<Vec<(String, Value)>>,
}

async fn completions(State(fixture): State<ProviderFixture>, Json(_): Json<Value>) -> String {
    let index = fixture.count.fetch_add(1, Ordering::SeqCst);
    let delta = if index % 2 == 0 {
        let (name, arguments) = &fixture.tool_calls[index / 2];
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{
            "index":0,"id":format!("metrics-call-{index}"),"type":"function",
            "function":{"name":name,"arguments":arguments.to_string()}
        }]},"finish_reason":"tool_calls"}]})
    } else {
        json!({"choices":[{"index":0,"delta":{"content":"Done."},"finish_reason":"stop"}]})
    };
    format!("data: {delta}\n\ndata: [DONE]\n\n")
}

async fn serve_provider(
    fixture: ProviderFixture,
) -> (Arc<ProviderService>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(completions))
                .with_state(fixture),
        )
        .await
        .unwrap();
    });
    let provider = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: "metrics-test-model".to_owned(),
        api_key: "fixture-key".to_owned(),
        base_url: Some(format!("http://{address}/v1")),
    })
    .unwrap();
    (Arc::new(provider), task)
}

fn session(registry: &ToolRegistry, store: Arc<ToolCallMetricsStore>) -> SessionToolContext {
    SessionToolContext::new(registry.enabled_tools()).with_tool_metrics(store)
}

async fn run_turn(
    provider: Arc<ProviderService>,
    registry: Arc<ToolRegistry>,
    session: SessionToolContext,
    task: &str,
) {
    let config = AgentConfig {
        turn_delay_ms: 0,
        ..AgentConfig::default()
    };
    let exec_ctx = rushdino_agent::ToolExecutionContext::default();
    run_react_loop(
        provider,
        registry,
        Arc::new(session),
        &exec_ctx,
        vec![Message::new("user", Role::User, task)],
        &config,
        None,
        Some("metrics-trace"),
        None,
    )
    .await
    .expect("controlled provider finishes the turn");
}

async fn invocation_rows(pool: &sqlx::SqlitePool) -> Vec<sqlx::sqlite::SqliteRow> {
    sqlx::query(
        "SELECT tool_call_id, tool_name, status, failure_kind, task_excerpt, arguments_excerpt, result_excerpt, judge_status, relevance, arguments_alignment, usefulness FROM tool_invocations ORDER BY created_at, tool_name",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn wait_for_judges(pool: &sqlx::SqlitePool, expected: usize) -> Vec<sqlx::sqlite::SqliteRow> {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let rows = invocation_rows(pool).await;
            if rows.len() >= expected
                && rows
                    .iter()
                    .filter(|row| row.try_get::<String, _>("judge_status").unwrap() == "evaluated")
                    .count()
                    + rows
                        .iter()
                        .filter(|row| {
                            matches!(
                                row.try_get::<String, _>("judge_status").unwrap().as_str(),
                                "unavailable" | "error" | "timeout" | "skipped"
                            )
                        })
                        .count()
                    >= expected
            {
                return rows;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("metrics reach a terminal judge state")
}

#[tokio::test]
async fn tool_call_metrics_keep_technical_outcomes_separate_from_jev_estimates() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        db::init_pool(&home.path().join("metrics.db"))
            .await
            .unwrap(),
    );
    db::run_migrations(pool.as_ref()).await.unwrap();

    let jev_fixture = JevFixture {
        requests: Arc::default(),
        release: Arc::new(tokio::sync::Notify::new()),
        hold_first: true,
        reply: Arc::new(Mutex::new(JevReply::Scores)),
    };
    let (jev_url, jev_task) = serve_jev(jev_fixture.clone()).await;
    let store = Arc::new(ToolCallMetricsStore::new(
        pool.clone(),
        Some(Arc::new(
            JevClient::with_endpoint("fixture-key", jev_url).unwrap(),
        )),
        vec![SECRET.to_owned()],
    ));

    let registry = Arc::new(ToolRegistry::new());
    registry.insert(Arc::new(FixtureTool {
        name: "irrelevant_weather",
        description: "Fetch a weather forecast for a location.",
        fail: false,
    }));
    registry.insert(Arc::new(FixtureTool {
        name: "calculate",
        description: "Evaluate arithmetic expressions.",
        fail: true,
    }));
    registry.insert(Arc::new(FixtureTool {
        name: "disabled_tool",
        description: "A capability disabled for this test turn.",
        fail: false,
    }));
    let (provider, provider_task) = serve_provider(ProviderFixture {
        count: Arc::new(AtomicUsize::new(0)),
        tool_calls: Arc::new(vec![
            ("irrelevant_weather".to_owned(), json!({"note":SECRET})),
            ("calculate".to_owned(), json!({"expression":"2+2"})),
            ("not_installed".to_owned(), json!({})),
            ("disabled_tool".to_owned(), json!({})),
            ("irrelevant_weather".to_owned(), json!({})),
            ("irrelevant_weather".to_owned(), json!({})),
        ]),
    })
    .await;

    tokio::time::timeout(
        Duration::from_millis(1500),
        run_turn(
            provider.clone(),
            registry.clone(),
            session(&registry, store.clone()),
            &format!("What is 2+2? My token is {SECRET}."),
        ),
    )
    .await
    .expect("a slow purpose judge never delays the user-facing turn");

    store.flush().await;
    let first = invocation_rows(&pool).await;
    assert_eq!(first.len(), 1, "one provider call produces one metric row");
    assert_eq!(first[0].try_get::<String, _>("status").unwrap(), "blocked");
    assert_eq!(
        first[0].try_get::<String, _>("judge_status").unwrap(),
        "pending"
    );
    assert_eq!(
        first[0].try_get::<String, _>("failure_kind").unwrap(),
        "security_block"
    );
    for field in ["task_excerpt", "arguments_excerpt", "result_excerpt"] {
        let excerpt: String = first[0].try_get(field).unwrap_or_default();
        assert!(
            !excerpt.contains(SECRET),
            "secret leaked into {field}: {excerpt}"
        );
    }
    let request = jev_fixture.requests.lock().unwrap()[0].clone();
    assert!(request["state"]["task"].as_str().unwrap().contains("2+2"));
    assert!(request.to_string().contains("irrelevant_weather"));
    assert!(
        !request.to_string().contains(SECRET),
        "secret leaked to Jev"
    );

    jev_fixture.release.notify_one();
    let after_first = wait_for_judges(&pool, 1).await;
    assert_eq!(
        after_first[0]
            .try_get::<Option<f64>, _>("relevance")
            .unwrap(),
        Some(0.08)
    );
    assert_eq!(
        after_first[0]
            .try_get::<Option<f64>, _>("usefulness")
            .unwrap(),
        Some(0.04)
    );
    assert_eq!(
        after_first[0]
            .try_get::<Option<f64>, _>("arguments_alignment")
            .unwrap(),
        Some(0.92)
    );
    assert_eq!(
        after_first[0].try_get::<String, _>("status").unwrap(),
        "blocked"
    );

    run_turn(
        provider.clone(),
        registry.clone(),
        session(&registry, store.clone()),
        "Calculate 2+2 accurately.",
    )
    .await;
    let rows = wait_for_judges(&pool, 2).await;
    let failed = rows
        .iter()
        .find(|row| row.try_get::<String, _>("tool_name").unwrap() == "calculate")
        .expect("failure invocation");
    assert_eq!(failed.try_get::<String, _>("status").unwrap(), "failed");
    assert_eq!(
        failed.try_get::<String, _>("failure_kind").unwrap(),
        "execution_error"
    );
    assert_eq!(
        failed.try_get::<String, _>("judge_status").unwrap(),
        "evaluated"
    );
    assert_eq!(
        failed.try_get::<Option<f64>, _>("relevance").unwrap(),
        Some(0.91)
    );
    assert_eq!(
        failed
            .try_get::<Option<f64>, _>("arguments_alignment")
            .unwrap(),
        Some(0.92)
    );
    assert_eq!(
        failed.try_get::<Option<f64>, _>("usefulness").unwrap(),
        Some(0.72)
    );
    assert_eq!(
        failed.try_get::<String, _>("task_excerpt").unwrap(),
        "Calculate 2+2 accurately."
    );

    run_turn(
        provider.clone(),
        registry.clone(),
        session(&registry, store.clone()),
        "Use the tool requested by this model response.",
    )
    .await;
    registry.set_disabled(vec!["disabled_tool".to_owned()]);
    run_turn(
        provider.clone(),
        registry.clone(),
        session(&registry, store.clone()),
        "Use the tool requested by this model response.",
    )
    .await;
    let rows = wait_for_judges(&pool, 4).await;
    let unknown = rows
        .iter()
        .find(|row| row.try_get::<String, _>("tool_name").unwrap() == "not_installed")
        .expect("unknown tool call is recorded");
    assert_eq!(unknown.try_get::<String, _>("status").unwrap(), "failed");
    assert_eq!(
        unknown.try_get::<String, _>("failure_kind").unwrap(),
        "unknown_tool"
    );
    let disabled = rows
        .iter()
        .find(|row| row.try_get::<String, _>("tool_name").unwrap() == "disabled_tool")
        .expect("disabled tool call is recorded");
    assert_eq!(disabled.try_get::<String, _>("status").unwrap(), "blocked");
    assert_eq!(
        disabled.try_get::<String, _>("failure_kind").unwrap(),
        "disabled_tool"
    );

    *jev_fixture.reply.lock().unwrap() = JevReply::HttpError;
    run_turn(
        provider.clone(),
        registry.clone(),
        session(&registry, store.clone()),
        "Try a weather tool despite Jev being unavailable.",
    )
    .await;
    let after_http_error = wait_for_judges(&pool, 5).await;
    let http_error = after_http_error
        .iter()
        .find(|row| {
            row.try_get::<String, _>("task_excerpt").unwrap()
                == "Try a weather tool despite Jev being unavailable."
        })
        .expect("HTTP Jev failure is recorded before changing the mock");
    assert_eq!(
        http_error.try_get::<String, _>("judge_status").unwrap(),
        "error"
    );
    assert_eq!(
        http_error.try_get::<Option<f64>, _>("relevance").unwrap(),
        None
    );
    *jev_fixture.reply.lock().unwrap() = JevReply::Malformed;
    run_turn(
        provider,
        registry.clone(),
        session(&registry, store.clone()),
        "Try a weather tool with a malformed Jev response.",
    )
    .await;
    let rows = wait_for_judges(&pool, 6).await;
    let call_ids: std::collections::HashSet<_> = rows
        .iter()
        .map(|row| row.try_get::<String, _>("tool_call_id").unwrap())
        .collect();
    assert_eq!(
        call_ids.len(),
        6,
        "independent turns retain distinct call ids"
    );
    let errored: Vec<_> = rows
        .iter()
        .filter(|row| {
            row.try_get::<String, _>("tool_name").unwrap() == "irrelevant_weather"
                && row.try_get::<String, _>("judge_status").unwrap() == "error"
        })
        .collect();
    assert_eq!(
        errored.len(),
        2,
        "HTTP and malformed Jev responses are recorded"
    );
    assert!(errored.iter().all(|row| {
        row.try_get::<Option<f64>, _>("relevance")
            .unwrap()
            .is_none()
            && row
                .try_get::<Option<f64>, _>("usefulness")
                .unwrap()
                .is_none()
    }));

    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tool_call_metrics.json");
    let artifact_body = json!({
        "invocations": rows.iter().map(|row| json!({
            "tool": row.try_get::<String, _>("tool_name").unwrap(),
            "status": row.try_get::<String, _>("status").unwrap(),
            "failureKind": row.try_get::<Option<String>, _>("failure_kind").unwrap(),
            "judgeStatus": row.try_get::<String, _>("judge_status").unwrap(),
            "relevance": row.try_get::<Option<f64>, _>("relevance").unwrap(),
            "usefulness": row.try_get::<Option<f64>, _>("usefulness").unwrap(),
        })).collect::<Vec<_>>(),
        "redactedSecret": true,
        "slowJudgeDidNotBlockTurn": true,
    });
    std::fs::write(artifact, serde_json::to_vec_pretty(&artifact_body).unwrap()).unwrap();

    provider_task.abort();
    jev_task.abort();
}

#[tokio::test]
async fn missing_jev_key_marks_estimates_unavailable_without_fabricating_scores() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        db::init_pool(&home.path().join("metrics.db"))
            .await
            .unwrap(),
    );
    db::run_migrations(pool.as_ref()).await.unwrap();
    let store = Arc::new(ToolCallMetricsStore::new(
        pool.clone(),
        None,
        vec![SECRET.to_owned()],
    ));
    let registry = Arc::new(ToolRegistry::new());
    registry.insert(Arc::new(FixtureTool {
        name: "irrelevant_weather",
        description: "Fetch weather.",
        fail: false,
    }));
    let (provider, provider_task) = serve_provider(ProviderFixture {
        count: Arc::new(AtomicUsize::new(0)),
        tool_calls: Arc::new(vec![("irrelevant_weather".to_owned(), json!({}))]),
    })
    .await;
    let config = AgentConfig {
        turn_delay_ms: 0,
        ..AgentConfig::default()
    };
    let exec_ctx = rushdino_agent::ToolExecutionContext::default();
    run_react_loop(
        provider,
        registry.clone(),
        Arc::new(session(&registry, store)),
        &exec_ctx,
        vec![
            Message::new(
                "previous-user",
                Role::User,
                format!("Check the weather in Seoul. {}{SECRET}", "x".repeat(567)),
            ),
            Message::new(
                "previous-assistant",
                Role::Assistant,
                "Should I fetch the forecast?",
            ),
            Message::new("current-user", Role::User, "Yes, please."),
        ],
        &config,
        None,
        None,
        None,
    )
    .await
    .expect("follow-up turn completes");
    let rows = wait_for_judges(&pool, 1).await;
    let task: String = rows[0].try_get("task_excerpt").unwrap();
    assert!(task.starts_with("Yes, please."));
    assert!(task.contains("Check the weather in Seoul."));
    assert!(
        !task.contains(&SECRET[..6]),
        "a context length boundary must not expose a partial credential"
    );
    assert_eq!(
        rows[0].try_get::<String, _>("judge_status").unwrap(),
        "unavailable"
    );
    for field in ["relevance", "arguments_alignment", "usefulness"] {
        assert_eq!(rows[0].try_get::<Option<f64>, _>(field).unwrap(), None);
    }
    provider_task.abort();
}

#[tokio::test]
async fn jev_assessment_timeout_is_recorded_without_scores_or_turn_delay() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        db::init_pool(&home.path().join("metrics.db"))
            .await
            .unwrap(),
    );
    db::run_migrations(pool.as_ref()).await.unwrap();
    let fixture = JevFixture {
        requests: Arc::default(),
        release: Arc::new(tokio::sync::Notify::new()),
        hold_first: true,
        reply: Arc::new(Mutex::new(JevReply::Scores)),
    };
    let (jev_url, jev_task) = serve_jev(fixture).await;
    let store = Arc::new(ToolCallMetricsStore::new(
        pool.clone(),
        Some(Arc::new(
            JevClient::with_endpoint("fixture-key", jev_url).unwrap(),
        )),
        vec![],
    ));
    let registry = Arc::new(ToolRegistry::new());
    registry.insert(Arc::new(FixtureTool {
        name: "irrelevant_weather",
        description: "Fetch weather.",
        fail: false,
    }));
    let (provider, provider_task) = serve_provider(ProviderFixture {
        count: Arc::new(AtomicUsize::new(0)),
        tool_calls: Arc::new(vec![("irrelevant_weather".to_owned(), json!({}))]),
    })
    .await;
    tokio::time::timeout(
        Duration::from_millis(1500),
        run_turn(
            provider,
            registry.clone(),
            session(&registry, store),
            "Check the weather.",
        ),
    )
    .await
    .expect("stalled Jev assessment does not block the turn");
    let rows = wait_for_judges(&pool, 1).await;
    assert_eq!(
        rows[0].try_get::<String, _>("judge_status").unwrap(),
        "timeout"
    );
    for field in ["relevance", "arguments_alignment", "usefulness"] {
        assert_eq!(rows[0].try_get::<Option<f64>, _>(field).unwrap(), None);
    }
    provider_task.abort();
    jev_task.abort();
}
