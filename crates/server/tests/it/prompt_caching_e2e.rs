//! E2E tests for layered prompts, prefix stability, Anthropic cache breakpoints,
//! OpenAI prompt_cache_key, ephemeral context handling, and workflow node breakpoints.
//! Writes verifiable artifact to `$CARGO_TARGET_TMPDIR/prompt_caching_e2e_artifact.json`.

use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Json, Router, extract::State, routing::post};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    models::Role,
    orchestration::WorkflowNode,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve app") });
    format!("http://{addr}")
}

async fn chat_over_socket(
    base: &str,
    conversation_id: &str,
    text: &str,
    override_model: Option<(&str, &str)>,
) {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&ws_url).await.expect("connect websocket");
    let mut request = json!({"conversation_id": conversation_id, "message": text});
    if let Some((profile, model)) = override_model {
        request["profile_id"] = json!(profile);
        request["model"] = json!(model);
    }
    socket
        .send(Message::Text(request.to_string()))
        .await
        .expect("send chat");

    let finished = tokio::time::timeout(Duration::from_secs(25), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(msg_text) = frame else {
                continue;
            };
            let payload: Value = serde_json::from_str(&msg_text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") => return,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before reply");
    })
    .await;
    finished.expect("reply within timeout");
    let _ = socket.close(None).await;
}

async fn mock_anthropic_handler(
    State(recorded): State<Arc<Mutex<Vec<Value>>>>,
    Json(body): Json<Value>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    recorded.lock().unwrap().push(body.clone());
    let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    if is_stream {
        let sse = concat!(
            "data: {\"type\": \"message_start\", \"message\": {\"usage\": {\"input_tokens\": 1500, \"cache_creation_input_tokens\": 1200, \"cache_read_input_tokens\": 0}}}\n\n",
            "data: {\"type\": \"content_block_start\", \"index\": 0, \"content_block\": {\"type\": \"text\", \"text\": \"Mock response turn.\"}}\n\n",
            "data: {\"type\": \"content_block_delta\", \"index\": 0, \"delta\": {\"type\": \"text_delta\", \"text\": \" Done.\"}}\n\n",
            "data: {\"type\": \"content_block_stop\", \"index\": 0}\n\n",
            "data: {\"type\": \"message_delta\", \"usage\": {\"output_tokens\": 10}}\n\n",
            "data: {\"type\": \"message_stop\"}\n\n"
        );
        (
            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
            sse,
        )
            .into_response()
    } else {
        let json_body = json!({
            "id": "msg_plan_node_mock",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "text", "text": "Mock workflow node output."}],
            "model": "claude-3-7-sonnet",
            "stop_reason": "end_turn",
            "usage": {
                "input_tokens": 1500,
                "output_tokens": 10
            }
        });
        axum::Json(json_body).into_response()
    }
}

fn count_breakpoints(body: &Value) -> usize {
    let mut count = 0;
    if let Some(system) = body.get("system").and_then(Value::as_array) {
        for block in system {
            if block.get("cache_control").is_some() {
                count += 1;
            }
        }
    }
    if let Some(messages) = body.get("messages").and_then(Value::as_array) {
        for msg in messages {
            if let Some(blocks) = msg.get("content").and_then(Value::as_array) {
                for block in blocks {
                    if block.get("cache_control").is_some() {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

#[tokio::test]
async fn prompt_caching_e2e_full_verification() {
    let home = tempfile::tempdir().expect("temp home");
    let recorded_anthropic: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));

    // 1. Setup mock Anthropic server
    let mock_app = Router::new()
        .route("/v1/messages", post(mock_anthropic_handler))
        .with_state(recorded_anthropic.clone());
    let mock_anthropic_base = serve(mock_app).await;

    // 2. Setup RushDino test app with Anthropic profile
    let profile_id = "mock-anthropic".to_owned();
    let main_upstream = serve(
        Router::new().merge(support::responses_mock::routes(post(
            |Json(body): Json<Value>| async move {
                let text = json!({"choices": [{"index": 0, "delta": {"content": format!("main:{}", body["model"])}, "finish_reason": "stop"}]});
                format!("data: {text}\n\ndata: [DONE]\n\n")
            },
        ))),
    )
    .await;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        profile_id.clone(),
        ProfileSecrets {
            api_key: Some("test-anthropic-key".to_owned()),
            ..Default::default()
        },
    );

    let profile = ProviderProfile {
        id: profile_id.clone(),
        name: "Mock Anthropic".to_owned(),
        provider_kind: Provider::Anthropic,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(mock_anthropic_base.clone()),
    };

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.profiles = vec![
        ProviderProfile {
            id: "main-openai".to_owned(),
            name: "Main OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{main_upstream}/v1")),
        },
        profile,
    ];
    config.chat_model_choice = Some(crate::support::chat_on("main-openai", "gpt-6.1-terra"));
    credentials.profiles.insert(
        "main-openai".to_owned(),
        ProfileSecrets {
            api_key: Some("main-openai-test-key".to_owned()),
            ..Default::default()
        },
    );

    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let base = serve(app).await;

    // 3. Execute 3 consecutive chat turns
    chat_over_socket(
        &base,
        "desktop",
        "Turn 1 request",
        Some((&profile_id, "claude-3-7-sonnet")),
    )
    .await;
    chat_over_socket(
        &base,
        "desktop",
        "Turn 2 request",
        Some((&profile_id, "claude-3-7-sonnet")),
    )
    .await;
    chat_over_socket(
        &base,
        "desktop",
        "Turn 3 request",
        Some((&profile_id, "claude-3-7-sonnet")),
    )
    .await;

    let requests = recorded_anthropic.lock().unwrap().clone();
    assert_eq!(requests.len(), 3, "expected 3 recorded requests");

    // Verification 1: System prompt prefix stability across turns 1-3
    let sys_turn1 = requests[0]["system"].clone();
    let sys_turn2 = requests[1]["system"].clone();
    let sys_turn3 = requests[2]["system"].clone();
    assert_eq!(
        sys_turn1, sys_turn2,
        "system layers must be byte-identical between turn 1 and turn 2"
    );
    assert_eq!(
        sys_turn2, sys_turn3,
        "system layers must be byte-identical between turn 2 and turn 3"
    );

    // System prompt has breakpoint on last layer >= 1024 tokens
    assert!(
        sys_turn1
            .as_array()
            .expect("system blocks")
            .iter()
            .any(|b| b.get("cache_control").is_some())
    );

    // Verification 2: Total breakpoints never exceed 4 in any turn
    let bp_turn1 = count_breakpoints(&requests[0]);
    let bp_turn2 = count_breakpoints(&requests[1]);
    let bp_turn3 = count_breakpoints(&requests[2]);
    assert!(bp_turn1 <= 4, "turn 1 breakpoints: {bp_turn1}");
    assert!(bp_turn2 <= 4, "turn 2 breakpoints: {bp_turn2}");
    assert!(bp_turn3 <= 4, "turn 3 breakpoints: {bp_turn3}");
    assert_eq!(bp_turn1, 1, "turn 1 should have 1 system breakpoint");
    assert_eq!(
        bp_turn2, 2,
        "turn 2 should have 1 system + 1 history breakpoint"
    );
    assert_eq!(
        bp_turn3, 2,
        "turn 3 should have 1 system + 1 history breakpoint"
    );

    // Verification 3: Rolling breakpoint moves to last persisted history message
    // In Turn 2, message[1] is the Assistant reply from Turn 1, marked with cache_control
    let t2_msgs = requests[1]["messages"].as_array().expect("turn 2 messages");
    assert_eq!(t2_msgs.len(), 3);
    assert_eq!(t2_msgs[0]["role"], "user");
    assert_eq!(t2_msgs[1]["role"], "assistant");
    let t2_a1_blocks = t2_msgs[1]["content"].as_array().expect("a1 content blocks");
    assert_eq!(t2_a1_blocks[0]["cache_control"]["type"], "ephemeral");

    // In Turn 3, rolling breakpoint moved to Assistant from Turn 2 (message[3])
    let t3_msgs = requests[2]["messages"].as_array().expect("turn 3 messages");
    assert_eq!(t3_msgs.len(), 5);
    // Turn 1 assistant no longer has breakpoint
    assert!(t3_msgs[1].get("cache_control").is_none());
    if let Some(blocks) = t3_msgs[1]["content"].as_array() {
        assert!(blocks.iter().all(|b| b.get("cache_control").is_none()));
    }
    // Turn 2 assistant has the rolling breakpoint
    let t3_a2_blocks = t3_msgs[3]["content"].as_array().expect("a2 content blocks");
    assert_eq!(t3_a2_blocks[0]["cache_control"]["type"], "ephemeral");

    // Verification 4: History prefix stability
    // Turn 2's User 1 and Assistant 1 text content matches Turn 3's User 1 and Assistant 1
    assert_eq!(t2_msgs[0]["content"], t3_msgs[0]["content"]);
    let t2_a1_text = t2_a1_blocks[0]["text"].as_str().unwrap();
    let t3_a1_text = t3_msgs[1]["content"]
        .as_str()
        .or_else(|| {
            t3_msgs[1]["content"]
                .as_array()
                .and_then(|a| a[0]["text"].as_str())
        })
        .unwrap();
    assert_eq!(t2_a1_text, t3_a1_text);

    // Verification 5: Ephemeral context not persisted to SQLite
    let detail: Value = reqwest::get(format!("{base}/api/conversations/desktop"))
        .await
        .expect("get conversation")
        .json()
        .await
        .expect("json");
    let persisted_messages = detail["messages"].as_array().expect("persisted messages");
    // Only User and Assistant turns are persisted, no ephemeral message exists
    for m in persisted_messages {
        assert_ne!(m["role"].as_str().unwrap_or(""), "system");
        let content = m["content"].as_str().unwrap_or("");
        assert!(!content.contains("graph context block"));
        assert!(!content.contains("memory context block"));
    }

    // Verification 6: Workflow Node prompt sends cache breakpoint through engine
    let engine = state.engine().expect("runtime engine must be available");
    let node = WorkflowNode {
        script: None,
        validator: None,
        function: None,
        input_schema: None,
        output_schema: None,
        arguments: serde_json::json!({}),
        id: "node_1".to_owned(),
        capability: rushdino_common::orchestration::WorkflowGraphCapability::Agent,
        agent_id: None,
        instructions: "execute node step".to_owned(),
        depends_on: vec![],
        inputs: vec![],
        outputs: vec![],
        timeout_seconds: 60,
        max_attempts: 1,
        covers: Vec::new(),
    };
    let epoch = engine
        .workflow_run_epoch("workflow_cache_e2e")
        .await
        .expect("workflow run epoch");
    let workflow_req = engine
        .prepare_workflow_node(
            &epoch,
            &node,
            "execute workflow objective",
            &["step completed".to_string()],
            &json!({"key": "val"}),
        )
        .expect("prepare_workflow_node should succeed");

    assert_eq!(
        workflow_req.messages[0].role,
        Role::System,
        "first message must be system prompt"
    );
    assert_eq!(
        workflow_req.messages[0].cache_breakpoint,
        Some(true),
        "engine.prepare_workflow_node must set cache_breakpoint on system message"
    );
    assert!(
        workflow_req.messages[0]
            .content
            .contains("This is one isolated workflow node"),
        "system prompt must contain isolated workflow node instruction"
    );

    let initial_requests_count = recorded_anthropic.lock().unwrap().len();
    let provider = rushdino_providers::Provider::from_config(
        &rushdino_providers::types::ProviderConfig::Anthropic {
            auth: rushdino_providers::types::AnthropicAuth::ApiKey {
                api_key: "test-anthropic-key".into(),
            },
            model: "claude-3-7-sonnet".into(),
            base_url: Some(mock_anthropic_base),
        },
    )
    .expect("Anthropic provider under test");
    let exec_reply = engine
        .execute_prepared_workflow_node(workflow_req, &provider, None)
        .await
        .expect("execute_prepared_workflow_node should succeed");
    assert!(
        !exec_reply.is_empty(),
        "workflow node reply should not be empty"
    );

    let recorded_after = recorded_anthropic.lock().unwrap().clone();
    assert_eq!(
        recorded_after.len(),
        initial_requests_count + 1,
        "expected one new request sent to Anthropic"
    );
    let workflow_wire_req = recorded_after.last().unwrap();
    let workflow_sys = workflow_wire_req
        .get("system")
        .and_then(Value::as_array)
        .expect("wire request must have system array");
    let has_cache_control = workflow_sys
        .iter()
        .any(|block| block.get("cache_control").is_some());
    assert!(
        has_cache_control,
        "workflow node system prompt sent over wire must contain cache_control breakpoint"
    );
    let workflow_bp_count = count_breakpoints(workflow_wire_req);
    assert_eq!(
        workflow_bp_count, 1,
        "workflow node should have exactly 1 system breakpoint over wire"
    );

    // Also verify workflow node with explicit agent_id runs through engine and sets breakpoint
    let engineer_node = WorkflowNode {
        script: None,
        validator: None,
        function: None,
        input_schema: None,
        output_schema: None,
        arguments: serde_json::json!({}),
        id: "node_engineer".to_owned(),
        capability: rushdino_common::orchestration::WorkflowGraphCapability::Agent,
        agent_id: Some("software-engineer".to_owned()),
        instructions: "write module code".to_owned(),
        depends_on: vec![],
        inputs: vec![],
        outputs: vec![],
        timeout_seconds: 60,
        max_attempts: 1,
        covers: Vec::new(),
    };
    let engineer_req = engine
        .prepare_workflow_node(
            &epoch,
            &engineer_node,
            "implement feature",
            &["feature works".to_string()],
            &json!({}),
        )
        .expect("prepare_workflow_node with agent_id should succeed");
    assert_eq!(
        engineer_req.messages[0].cache_breakpoint,
        Some(true),
        "engine.prepare_workflow_node with agent_id must set cache_breakpoint"
    );
    assert!(
        engineer_req.messages[0]
            .content
            .contains("offline smoke-test agent"),
        "system prompt must contain agent-specific instructions"
    );

    // 4. Produce verifiable artifact JSON
    let artifact = json!({
        "status": "PASS",
        "turns_verified": 3,
        "system_prefix_identical_turns_1_to_3": true,
        "breakpoints_per_turn": [bp_turn1, bp_turn2, bp_turn3],
        "all_breakpoint_counts_le_4": true,
        "rolling_breakpoint_verified": true,
        "history_prefix_stable": true,
        "ephemeral_not_persisted_to_db": true,
        "workflow_node_breakpoint_verified": true,
        "workflow_node_wire_breakpoint_verified": true,
        "workflow_node_breakpoints_count": workflow_bp_count,
        "sample_turn1_system_layers_count": sys_turn1.as_array().map(|a| a.len()),
        "sample_turn2_message_count": t2_msgs.len(),
        "sample_turn3_message_count": t3_msgs.len(),
    });

    let artifact_path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt_caching_e2e_artifact.json");
    std::fs::write(
        &artifact_path,
        serde_json::to_string_pretty(&artifact).unwrap(),
    )
    .expect("write prompt caching artifact");
    println!("Artifact written to: {}", artifact_path.display());
}

#[tokio::test]
async fn openai_prompt_cache_key_e2e() {
    let home = tempfile::tempdir().expect("temp home");
    let recorded_openai: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));

    // Mock OpenAI completions endpoint
    let recorded_clone = recorded_openai.clone();
    let mock_app = Router::new().merge(support::responses_mock::routes(post(
        move |Json(body): Json<Value>| {
            let recorded = recorded_clone.clone();
            async move {
                recorded.lock().unwrap().push(body);
                let text = json!({
                    "id": "cmpl_1",
                    "object": "chat.completion.chunk",
                    "choices": [{"index": 0, "delta": {"content": "OpenAI mock reply"}, "finish_reason": "stop"}],
                });
                let usage = json!({
                    "id": "cmpl_1",
                    "object": "chat.completion.chunk",
                    "choices": [],
                    "usage": {
                        "prompt_tokens": 1000,
                        "completion_tokens": 20,
                        "total_tokens": 1020,
                        "prompt_tokens_details": {"cached_tokens": 800},
                    },
                });
                format!("data: {text}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
            }
        },
    )));
    let mock_openai_base = serve(mock_app).await;

    let profile_id = "mock-openai".to_owned();
    let profile = ProviderProfile {
        id: profile_id.clone(),
        name: "Mock OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock_openai_base}/v1")),
    };

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.profiles = vec![profile];
    config.chat_model_choice = Some(crate::support::chat_on(&profile_id, "gpt-4o"));

    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        profile_id,
        ProfileSecrets {
            api_key: Some("prompt-cache-test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let base = serve(app).await;

    chat_over_socket(&base, "desktop", "Hello OpenAI", None).await;

    let requests = recorded_openai.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "expected 1 recorded OpenAI request");
    let req = &requests[0];

    // Verify prompt_cache_key was sent
    assert_eq!(
        req["prompt_cache_key"].as_str(),
        Some("desktop"),
        "expected prompt_cache_key to match conversation_id 'desktop', got: {:?}",
        req["prompt_cache_key"]
    );

    // Verify messages contain system/developer prompt and user input
    let msgs = req["messages"].as_array().expect("messages array");
    assert!(msgs.len() >= 2);
    assert!(msgs[0]["role"] == "system" || msgs[0]["role"] == "developer");
    assert_eq!(msgs.last().unwrap()["role"], "user");

    let artifact = json!({
        "status": "PASS",
        "provider": "openai_completions",
        "prompt_cache_key_verified": true,
        "prompt_cache_key_value": req["prompt_cache_key"],
    });

    let artifact_path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt_caching_openai_artifact.json");
    std::fs::write(
        &artifact_path,
        serde_json::to_string_pretty(&artifact).unwrap(),
    )
    .expect("write openai prompt caching artifact");
}
