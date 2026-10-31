//! Failure cases: schemas are sent to Jev, the current task is lost, weak
//! candidates or ties cross the selection cap, missing keys make requests,
//! Jev errors escape instead of falling back, disabled or teammate tools leak,
//! partial batches activate tools, turn selections persist, tool_search cannot
//! add a later capability, Agent mode performs Jev selection, and a follow-up
//! such as "Add bread to that list." reaches Jev without the earlier turns.

use std::{
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_agent::{
    react_loop::run_react_loop,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    AgentConfig,
};
use rushdino_common::{
    config::ToolSelection,
    jev::JevClient,
    models::{Message, Role},
    AppConfig,
};
use rushdino_providers::{types::ProviderConfig, ProviderService};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::Notify};

struct FakeTool {
    name: String,
}

impl FakeTool {
    fn shared(name: impl Into<String>) -> Arc<dyn Tool> {
        Arc::new(Self { name: name.into() })
    }
}

#[async_trait]
impl Tool for FakeTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        "Task capability for a controlled Jev ranking fixture."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"schema_marker": {"type": "string"}},
            "required": ["schema_marker"]
        })
    }

    async fn execute(&self, args: Value) -> rushdino_common::Result<String> {
        Ok(json!({"tool": self.name, "args": args}).to_string())
    }
}

fn register(registry: &ToolRegistry, name: &str) {
    registry.insert(FakeTool::shared(name));
}

fn registry() -> Arc<ToolRegistry> {
    let registry = Arc::new(ToolRegistry::new());
    register(&registry, "message");
    register(&registry, "request_user_input");
    for letter in 'a'..='k' {
        register(&registry, &format!("tool_{letter}"));
    }
    register(&registry, "tool_z");
    registry
}

fn names(context: &SessionToolContext) -> Vec<String> {
    context
        .active_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect()
}

fn expected_core() -> Vec<String> {
    vec![
        "message".to_owned(),
        "request_user_input".to_owned(),
        "tool_search".to_owned(),
    ]
}

#[derive(Clone, Copy)]
enum JevMode {
    TiedScores,
    BatchScores,
    BatchFailure,
    TaskSpecific,
    HttpError,
    Malformed,
    WaitForRelease,
}

#[derive(Clone)]
struct JevStub {
    requests: Arc<Mutex<Vec<Value>>>,
    authorizations: Arc<Mutex<Vec<Option<String>>>>,
    mode: Arc<RwLock<JevMode>>,
    release: Arc<Notify>,
}

impl JevStub {
    fn set_mode(&self, mode: JevMode) {
        *self.mode.write().unwrap() = mode;
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

async fn mock_jev(
    State(stub): State<JevStub>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    stub.requests.lock().unwrap().push(body.clone());
    stub.authorizations.lock().unwrap().push(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
    );
    let mode = *stub.mode.read().unwrap();
    let candidates = body["state"]["candidates"]
        .as_array()
        .expect("Jev candidate strings");
    if matches!(mode, JevMode::BatchFailure)
        && candidates
            .first()
            .and_then(Value::as_str)
            .is_some_and(|candidate| candidate.starts_with("batch_32:"))
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "second batch fixture"})),
        )
            .into_response();
    }
    match mode {
        JevMode::HttpError => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error": "fixture"})),
            )
                .into_response();
        }
        JevMode::Malformed => {
            return Json(json!({"answers": {}})).into_response();
        }
        JevMode::WaitForRelease => stub.release.notified().await,
        JevMode::TiedScores
        | JevMode::BatchScores
        | JevMode::BatchFailure
        | JevMode::TaskSpecific => {}
    }

    let query = body["state"]["query"].as_str().unwrap_or_default();
    let mut answers = serde_json::Map::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let candidate = candidate.as_str().expect("candidate is compact text");
        let score = match mode {
            JevMode::TiedScores => {
                if candidate.starts_with("tool_z:") {
                    0.49
                } else {
                    0.5
                }
            }
            JevMode::BatchScores => {
                if candidate.starts_with("batch_32:") {
                    0.95
                } else {
                    0.6
                }
            }
            JevMode::BatchFailure => 0.6,
            JevMode::TaskSpecific if query.contains("Delegated task") => {
                if candidate.starts_with("tool_b:") {
                    0.82
                } else {
                    0.06
                }
            }
            JevMode::TaskSpecific => {
                if candidate.starts_with("tool_a:") {
                    0.93
                } else {
                    0.04
                }
            }
            JevMode::HttpError | JevMode::Malformed | JevMode::WaitForRelease => 0.0,
        };
        answers.insert(
            format!("candidate_{index}"),
            json!({"type": "noul", "noul": score}),
        );
    }
    Json(json!({"model": "jev-latest", "answers": answers})).into_response()
}

async fn serve_jev(stub: JevStub) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/v1/systemone", post(mock_jev))
        .with_state(stub);
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{address}/v1/systemone"), task)
}

fn jev_client(endpoint: &str) -> Arc<JevClient> {
    Arc::new(JevClient::with_endpoint("tool-selection-test-key", endpoint).unwrap())
}

fn context(registry: &ToolRegistry, jev: Option<Arc<JevClient>>) -> SessionToolContext {
    SessionToolContext::new(registry.enabled_tools()).with_jev(jev)
}

fn search_tool(registry: &ToolRegistry) -> Arc<dyn Tool> {
    registry.get("tool_search").expect("virtual tool_search")
}

fn user_message(id: &str, content: &str, ephemeral: bool) -> Message {
    let mut message = Message::new(id, Role::User, content);
    message.is_ephemeral = Some(ephemeral);
    message
}

type ProviderLog = Arc<Mutex<Vec<Value>>>;

async fn mock_provider(State(log): State<ProviderLog>, Json(body): Json<Value>) -> String {
    log.lock().unwrap().push(body);
    let chunk = json!({
        "id": "tool-selection-provider",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}],
    });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn serve_provider(log: ProviderLog) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_provider))
        .with_state(log);
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{address}/v1"), task)
}

async fn run_turn(
    provider: Arc<ProviderService>,
    registry: Arc<ToolRegistry>,
    session: Arc<SessionToolContext>,
    messages: Vec<Message>,
    config: AgentConfig,
) {
    run_react_loop(
        provider, registry, session, messages, &config, None, None, None,
    )
    .await
    .expect("mock provider completes the turn");
}

#[tokio::test]
async fn jev_tool_selection_ranks_safely_and_runs_before_model_turns() {
    let stub = JevStub {
        requests: Arc::new(Mutex::new(Vec::new())),
        authorizations: Arc::new(Mutex::new(Vec::new())),
        mode: Arc::new(RwLock::new(JevMode::TiedScores)),
        release: Arc::new(Notify::new()),
    };
    let (endpoint, jev_task) = serve_jev(stub.clone()).await;
    let jev = jev_client(&endpoint);
    let registry = registry();
    let configured = context(&registry, Some(jev.clone()));

    // Jev is off by default (ADR 0044); this suite turns it on explicitly.
    assert_eq!(AgentConfig::default().tool_selection, ToolSelection::Agent);
    assert_eq!(
        AppConfig::default().agent.tool_selection,
        ToolSelection::Agent
    );

    let (turn_registry, turn_context) = configured.for_turn(&registry);
    assert_eq!(names(&turn_context), expected_core());
    turn_context
        .select_tools_for_turn("Tìm các công cụ có thể tìm lại quyết định cũ")
        .await;
    let selected_names = names(&turn_context);
    let expected_selected = (b'a'..=b'j')
        .map(|letter| format!("tool_{}", letter as char))
        .collect::<Vec<_>>();
    for name in &expected_selected {
        assert!(
            selected_names.contains(name),
            "missing selected tool {name}: {selected_names:?}"
        );
    }
    for name in expected_core() {
        assert!(selected_names.contains(&name));
    }
    assert!(!selected_names.contains(&"tool_k".to_owned()));
    assert!(!selected_names.contains(&"tool_z".to_owned()));
    assert!(turn_registry.get("tool_a").is_some());

    let first_request = stub.requests().into_iter().next().expect("Jev request");
    assert_eq!(
        first_request["state"]["query"],
        "Tìm các công cụ có thể tìm lại quyết định cũ"
    );
    let candidates = first_request["state"]["candidates"]
        .as_array()
        .expect("compact candidates");
    assert_eq!(candidates.len(), 12);
    assert!(candidates.iter().all(Value::is_string));
    assert!(candidates.iter().any(|candidate| {
        candidate
            .as_str()
            .is_some_and(|text| text.starts_with("tool_a:") && text.contains("Task capability"))
    }));
    assert!(candidates
        .iter()
        .all(|candidate| !candidate.as_str().unwrap().contains("schema_marker")));
    let questions = first_request["questions"]
        .as_object()
        .expect("Jev questions");
    assert_eq!(questions.len(), candidates.len());
    for index in 0..candidates.len() {
        let question = &questions[&format!("candidate_{index}")];
        assert_eq!(question["type"], "noul");
        assert!(question["instructions"]
            .as_str()
            .unwrap()
            .contains("user's task"));
    }
    assert_eq!(
        stub.authorizations.lock().unwrap().as_slice(),
        &[Some("Bearer tool-selection-test-key".to_owned())]
    );

    let search_result: Value = serde_json::from_str(
        &search_tool(&turn_registry)
            .execute(json!({"query": "tool_z"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(search_result["tools"][0]["name"], "tool_z");
    assert!(names(&turn_context).contains(&"tool_z".to_owned()));

    let (_, fresh_context) = configured.for_turn(&registry);
    assert_eq!(names(&fresh_context), expected_core());
    assert!(!names(&fresh_context).contains(&"tool_a".to_owned()));

    let batch_registry = Arc::new(ToolRegistry::new());
    register(&batch_registry, "message");
    register(&batch_registry, "request_user_input");
    for index in 0..33 {
        register(&batch_registry, &format!("batch_{index:02}"));
    }
    let batch_context = context(&batch_registry, Some(jev.clone()));
    stub.set_mode(JevMode::BatchScores);
    let batch_requests_before = stub.requests().len();
    let (_, batch_turn) = batch_context.for_turn(&batch_registry);
    batch_turn
        .select_tools_for_turn("Rank capabilities across multiple Jev batches")
        .await;
    let selected_batch: Vec<_> = names(&batch_turn)
        .into_iter()
        .filter(|name| name.starts_with("batch_"))
        .collect();
    let mut expected_batch = (0..9)
        .map(|index| format!("batch_{index:02}"))
        .collect::<Vec<_>>();
    expected_batch.push("batch_32".to_owned());
    assert_eq!(selected_batch, expected_batch);
    let batch_requests = stub.requests();
    assert_eq!(batch_requests.len(), batch_requests_before + 2);
    assert_eq!(
        batch_requests[batch_requests_before]["state"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        32
    );
    assert_eq!(
        batch_requests[batch_requests_before + 1]["state"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    stub.set_mode(JevMode::BatchFailure);
    let failed_batch_before = stub.requests().len();
    let (_, failed_batch_turn) = batch_context.for_turn(&batch_registry);
    failed_batch_turn
        .select_tools_for_turn("Do not partially select tools when batch two fails")
        .await;
    assert_eq!(names(&failed_batch_turn), expected_core());
    assert_eq!(stub.requests().len(), failed_batch_before + 2);
    stub.set_mode(JevMode::TiedScores);

    let teammate = configured.for_teammate(&["message", "request_user_input", "tool_b"]);
    let (_, teammate_turn) = teammate.for_turn(&registry);
    teammate_turn
        .select_tools_for_turn("Tìm công cụ nhiệm vụ của nhóm")
        .await;
    let teammate_names = names(&teammate_turn);
    assert!(teammate_names.contains(&"tool_b".to_owned()));
    assert!(!teammate_names.contains(&"tool_a".to_owned()));
    let teammate_request = stub.requests().last().cloned().unwrap();
    assert_eq!(
        teammate_request["state"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(teammate_request["state"]["candidates"][0]
        .as_str()
        .unwrap()
        .starts_with("tool_b:"));

    registry.set_disabled(vec!["tool_c".to_owned()]);
    let (disabled_registry, disabled_context) = configured.for_turn(&registry);
    disabled_context
        .select_tools_for_turn("Tìm các công cụ có thể tìm lại quyết định cũ")
        .await;
    assert!(disabled_registry.get("tool_c").is_none());
    assert!(!names(&disabled_context).contains(&"tool_c".to_owned()));
    let disabled_request = stub.requests().last().cloned().unwrap();
    assert!(disabled_request["state"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .all(|candidate| !candidate.as_str().unwrap().starts_with("tool_c:")));
    registry.set_disabled(Vec::new());

    let calls_before_no_key = stub.requests().len();
    let no_key = context(&registry, None);
    let (_, no_key_turn) = no_key.for_turn(&registry);
    no_key_turn
        .select_tools_for_turn("Tìm công cụ để tra cứu")
        .await;
    assert_eq!(names(&no_key_turn), expected_core());
    assert_eq!(stub.requests().len(), calls_before_no_key);

    for mode in [JevMode::HttpError, JevMode::Malformed] {
        stub.set_mode(mode);
        let fallback_context = context(&registry, Some(jev.clone()));
        let (_, fallback_turn) = fallback_context.for_turn(&registry);
        fallback_turn
            .select_tools_for_turn("Find a tool for a task")
            .await;
        assert_eq!(names(&fallback_turn), expected_core());
    }

    stub.set_mode(JevMode::WaitForRelease);
    let timeout_context = context(&registry, Some(jev.clone()));
    let (_, timeout_turn) = timeout_context.for_turn(&registry);
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_millis(2500),
        timeout_turn.select_tools_for_turn("Find a tool for a task"),
    )
    .await
    .expect("selection timeout falls back within its two-second budget");
    assert!(started.elapsed() < Duration::from_millis(2500));
    assert_eq!(names(&timeout_turn), expected_core());
    stub.release.notify_one();

    stub.set_mode(JevMode::TaskSpecific);
    let provider_requests: ProviderLog = Arc::new(Mutex::new(Vec::new()));
    let (provider_url, provider_task) = serve_provider(provider_requests.clone()).await;
    let provider = Arc::new(
        ProviderService::from_config(&ProviderConfig::Ollama {
            base_url: provider_url,
            model: "tool-selection-model".to_owned(),
            api_key: None,
        })
        .unwrap(),
    );
    let jev_config = AgentConfig {
        max_iterations: 1,
        tool_selection: ToolSelection::Jev,
        ..AgentConfig::default()
    };
    run_turn(
        provider.clone(),
        registry.clone(),
        Arc::new(context(&registry, Some(jev.clone()))),
        vec![
            user_message("old", "Older unrelated request", false),
            user_message("task", "Tìm file cấu hình của dự án", false),
            user_message(
                "runtime",
                "[runtime context — ephemeral]\nCurrent time: now",
                true,
            ),
        ],
        jev_config.clone(),
    )
    .await;
    let selected_query = stub.requests().last().cloned().unwrap();
    assert!(selected_query["state"]["query"]
        .as_str()
        .unwrap()
        .starts_with("Tìm file cấu hình của dự án"));
    let first_provider_turn = provider_requests.lock().unwrap()[0].clone();
    let first_provider_tools: Vec<_> = first_provider_turn["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert!(first_provider_tools.contains(&"tool_a"));
    assert!(!first_provider_tools.contains(&"tool_b"));

    run_turn(
        provider.clone(),
        registry.clone(),
        Arc::new(context(&registry, Some(jev.clone()))),
        vec![
            user_message(
                "delegated",
                "Delegated task: inspect the user's team tools",
                true,
            ),
            user_message(
                "runtime-2",
                "[runtime context — ephemeral]\nCurrent time: now",
                true,
            ),
        ],
        jev_config.clone(),
    )
    .await;
    let delegated_query = stub.requests().last().cloned().unwrap();
    assert_eq!(
        delegated_query["state"]["query"],
        "Delegated task: inspect the user's team tools"
    );
    let second_provider_turn = provider_requests.lock().unwrap()[1].clone();
    let second_provider_tools: Vec<_> = second_provider_turn["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert!(second_provider_tools.contains(&"tool_b"));
    assert!(!second_provider_tools.contains(&"tool_a"));

    let jev_calls_before_agent_mode = stub.requests().len();
    let mut agent_config = jev_config;
    agent_config.tool_selection = ToolSelection::Agent;
    run_turn(
        provider,
        registry.clone(),
        Arc::new(context(&registry, Some(jev.clone()))),
        vec![user_message("agent-mode", "Search for a tool", false)],
        agent_config,
    )
    .await;
    assert_eq!(stub.requests().len(), jev_calls_before_agent_mode);
    let agent_provider_turn = provider_requests.lock().unwrap()[2].clone();
    let agent_provider_tools: Vec<_> = agent_provider_turn["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        agent_provider_tools,
        expected_core()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );

    let requests = stub.requests();
    let artifact = json!({
        "successfulSelection": selected_names,
        "exactThresholdIncluded": true,
        "belowThresholdExcluded": true,
        "selectionCap": 10,
        "compactCandidates": candidates.len(),
        "globalBatchRanking": selected_batch,
        "failedSecondBatchPartialSelection": false,
        "teammateSelection": teammate_names,
        "disabledToolExcluded": true,
        "noKeyMadeNoRequest": true,
        "failureFallbacks": ["http", "malformed", "timeout"],
        "userQuery": selected_query["state"]["query"],
        "delegatedFallbackQuery": delegated_query["state"]["query"],
        "agentModeSkippedJev": true,
        "jevRequests": requests.len(),
        "providerTurns": provider_requests.lock().unwrap().len()
    });
    let artifact_path =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("jev_tool_selection.json");
    std::fs::write(
        &artifact_path,
        serde_json::to_vec_pretty(&artifact).unwrap(),
    )
    .unwrap();
    jev_task.abort();
    provider_task.abort();
}

#[tokio::test]
async fn jev_selection_for_a_follow_up_sees_the_earlier_turns() {
    let stub = JevStub {
        requests: Arc::new(Mutex::new(Vec::new())),
        authorizations: Arc::new(Mutex::new(Vec::new())),
        mode: Arc::new(RwLock::new(JevMode::TaskSpecific)),
        release: Arc::new(Notify::new()),
    };
    let (endpoint, jev_task) = serve_jev(stub.clone()).await;
    let provider_requests: ProviderLog = Arc::new(Mutex::new(Vec::new()));
    let (provider_url, provider_task) = serve_provider(provider_requests).await;
    let provider = Arc::new(
        ProviderService::from_config(&ProviderConfig::Ollama {
            base_url: provider_url,
            model: "tool-selection-model".to_owned(),
            api_key: None,
        })
        .unwrap(),
    );
    let registry = registry();
    run_turn(
        provider,
        registry.clone(),
        Arc::new(context(&registry, Some(jev_client(&endpoint)))),
        vec![
            user_message(
                "create",
                "Create /tmp/groceries/todo.md with a list of two items: eggs and milk.",
                false,
            ),
            Message::new(
                "created",
                Role::Assistant,
                "Created /tmp/groceries/todo.md with eggs and milk.",
            ),
            user_message("follow-up", "Add bread to that list.", false),
            user_message(
                "runtime",
                "[runtime context — ephemeral]\nCurrent time: now",
                true,
            ),
        ],
        AgentConfig {
            max_iterations: 1,
            tool_selection: ToolSelection::Jev,
            ..AgentConfig::default()
        },
    )
    .await;

    let query = stub.requests().last().cloned().unwrap()["state"]["query"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(query.starts_with("Add bread to that list."), "{query}");
    assert!(query.contains("/tmp/groceries/todo.md"), "{query}");
    assert!(query.contains("Created /tmp/groceries/todo.md"), "{query}");
    assert!(!query.contains("Current time"), "{query}");
    jev_task.abort();
    provider_task.abort();
}
