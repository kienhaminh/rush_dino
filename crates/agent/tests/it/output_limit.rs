//! Output-limit recovery through the public harness and real provider transports.
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_agent::{
    react_loop::run_react_loop,
    tool_registry::{SessionToolContext, ToolRegistry},
    AgentConfig,
};
use rushdino_common::models::{Message, Role};
use rushdino_providers::{
    types::{AnthropicAuth, ChatResponse, OpenAIAuth, ProviderConfig},
    Provider, ProviderService,
};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
enum Wire {
    Completions,
    Responses,
    Anthropic,
}

#[derive(Clone)]
struct Script {
    wire: Wire,
    replies: Arc<Vec<Value>>,
    requests: Arc<Mutex<Vec<Value>>>,
    pause_at: Arc<AtomicUsize>,
    arrived: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Semaphore>,
}

async fn reply(State(script): State<Script>, Json(body): Json<Value>) -> String {
    let index = {
        let mut requests = script.requests.lock().unwrap();
        requests.push(body);
        requests.len() - 1
    };
    if index == script.pause_at.load(Ordering::SeqCst) {
        script.arrived.notify_one();
        script.release.acquire().await.unwrap().forget();
    }
    let response = &script.replies[index.min(script.replies.len() - 1)];
    let text = response["text"].as_str().unwrap_or_default();
    let limited = response["limited"] == true;
    let calls = response["calls"].as_array().cloned().unwrap_or_default();
    match script.wire {
        Wire::Completions => {
            let reason = response["reason"].as_str().unwrap_or(if limited {
                "length"
            } else if calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            });
            let tool_calls: Vec<_> = calls
                .iter()
                .enumerate()
                .map(|(ordinal, call)| {
                    json!({
                        "index":ordinal,"id":format!("call-{index}-{ordinal}"),"type":"function",
                        "function":{"name":call["name"],"arguments":call["arguments"].to_string()}
                    })
                })
                .collect();
            let chunk = json!({"choices":[{"delta":{"content":text,"tool_calls":tool_calls},"finish_reason":reason}]});
            let usage = json!({"choices":[],"usage":{"prompt_tokens":3,"completion_tokens":7,"total_tokens":10}});
            format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
        }
        Wire::Responses => {
            let mut events = String::new();
            for (ordinal, call) in calls.iter().enumerate() {
                let item = json!({"type":"function_call","id":format!("fc_{index}_{ordinal}"),
                    "call_id":format!("call-{index}-{ordinal}"),"name":call["name"],
                    "arguments":call["arguments"].to_string()});
                for event_type in ["response.output_item.added", "response.output_item.done"] {
                    events.push_str(&format!(
                        "data: {}\n\n",
                        json!({"type":event_type,"item":item})
                    ));
                }
            }
            let delta = json!({"type":"response.output_text.delta","delta":text});
            let done = json!({"type":if limited {"response.incomplete"} else {"response.completed"},
                "response":{"status":if limited {"incomplete"} else {"completed"},
                    "incomplete_details":{"reason":"max_output_tokens"},
                    "usage":{"input_tokens":3,"output_tokens":7}}});
            format!("{events}data: {delta}\n\ndata: {done}\n\n")
        }
        Wire::Anthropic => {
            let mut content = Vec::new();
            if response["signed"] == true {
                content
                    .push(json!({"type":"thinking","thinking":"","signature":"fixture-signature"}));
            }
            content.push(json!({"type":"text","text":text}));
            content.extend(calls.iter().enumerate().map(|(ordinal, call)| {
                json!({
                    "type":"tool_use","id":format!("call-{index}-{ordinal}"),
                    "name":call["name"],"input":call["arguments"]
                })
            }));
            json!({"content":content,
                "stop_reason":if limited {"max_tokens"} else {"end_turn"},
                "usage":{"input_tokens":3,"output_tokens":7}})
            .to_string()
        }
    }
}

struct Fixture {
    provider: Arc<Provider>,
    script: Script,
    server: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new(wire: Wire, replies: Vec<Value>) -> Self {
        let script = Script {
            wire,
            replies: Arc::new(replies),
            requests: Arc::new(Mutex::new(Vec::new())),
            pause_at: Arc::new(AtomicUsize::new(usize::MAX)),
            arrived: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Semaphore::new(0)),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = Some(format!("http://{}/v1", listener.local_addr().unwrap()));
        let app = Router::new()
            .route("/v1/chat/completions", post(reply))
            .route("/v1/responses", post(reply))
            .route("/v1/messages", post(reply))
            .with_state(script.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = match wire {
            Wire::Completions => ProviderConfig::OpenRouter {
                api_key: "fixture-key".into(),
                model: "fixture".into(),
                base_url,
            },
            Wire::Responses => ProviderConfig::OpenAI {
                auth: OpenAIAuth::ApiKey {
                    api_key: "fixture-key".into(),
                },
                model: "gpt-5".into(),
                base_url,
            },
            Wire::Anthropic => ProviderConfig::Anthropic {
                auth: AnthropicAuth::ApiKey {
                    api_key: "fixture-key".into(),
                },
                model: "claude-sonnet-4-5".into(),
                base_url: base_url.map(|url| url.trim_end_matches("/v1").to_owned()),
            },
        };
        Self {
            provider: Arc::new(ProviderService::from_config(&config).unwrap()),
            script,
            server,
        }
    }

    async fn run(
        &self,
        registry: Arc<ToolRegistry>,
        max_iterations: usize,
    ) -> rushdino_common::Result<(
        ChatResponse,
        Vec<Message>,
        Vec<rushdino_agent::react_loop::ToolTimingRecord>,
    )> {
        run_react_loop(
            self.provider.clone(),
            registry.clone(),
            Arc::new(SessionToolContext::new(registry.enabled_tools())),
            vec![Message::new("question", Role::User, "Explain the result.")],
            &AgentConfig {
                max_iterations,
                ..AgentConfig::default()
            },
            None,
            None,
            None,
        )
        .await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

#[tokio::test]
async fn steering_during_truncation_discards_the_stale_partial_answer() {
    use rushdino_agent::{
        approval_checkpoint::{bind_pool, scope},
        caller::{PermissionPolicy, Turn},
        tools::bash::{with_tool_execution_context, ToolExecutionContext},
    };
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run','assistant','running','desktop','test','p','m','now','now')")
        .execute(pool.as_ref()).await.unwrap();
    let fixture = Fixture::new(
        Wire::Completions,
        vec![
            json!({"text":"Stale partial answer", "limited":true}),
            json!({"text":"Updated answer."}),
        ],
    )
    .await;
    fixture.script.pause_at.store(0, Ordering::SeqCst);
    let context = ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("desktop".into()),
        run_id: Some("run".into()),
        delegation_depth: 0,
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        turn: Turn::Main,
        permission_policy: PermissionPolicy::Standard,
        permission_task: None,
        ..Default::default()
    };
    let result = scope(
        json!({"run_id":"run"}),
        bind_pool(pool.clone(), with_tool_execution_context(context, async {
            let (result, ()) = tokio::join!(
                fixture.run(Arc::new(ToolRegistry::new()), 0),
                async {
                    fixture.script.arrived.notified().await;
                    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES('steer','desktop','user','Use the updated instructions.','2026-11-14T00:00:00Z')")
                        .execute(pool.as_ref()).await.unwrap();
                    sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES('run','steer','steer')")
                        .execute(pool.as_ref()).await.unwrap();
                    fixture.script.release.add_permits(1);
                }
            );
            result
        })),
    )
    .await
    .unwrap();
    assert_eq!(result.0.content, "Updated answer.");
    let requests = fixture.script.requests.lock().unwrap();
    assert_eq!(
        requests.len(),
        2,
        "steering must reach the continuation, not a later call"
    );
    let next = requests[1].to_string();
    assert!(next.contains("Use the updated instructions."));
    assert!(!next.contains("Stale partial answer"));
}

#[tokio::test]
async fn truncated_text_continues_without_spending_tool_rounds_on_every_wire() {
    for wire in [Wire::Completions, Wire::Responses, Wire::Anthropic] {
        let fixture = Fixture::new(
            wire,
            vec![
                json!({"text":"The answer is ","limited":true}),
                json!({"text":"forty-","limited":true}),
                json!({"text":"two.","limited":false}),
            ],
        )
        .await;
        let (response, transcript, timing) =
            fixture.run(Arc::new(ToolRegistry::new()), 0).await.unwrap();
        assert_eq!(response.content, "The answer is forty-two.", "{wire:?}");
        assert_eq!(response.usage.unwrap().total_tokens, 30);
        assert_eq!(
            transcript.len(),
            2,
            "continuation instructions are not chat messages"
        );
        assert_eq!(transcript[1].content, "The answer is forty-two.");
        assert!(timing.is_empty());
        let requests = fixture.script.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].to_string().contains("forty-"));
    }
}

#[tokio::test]
async fn an_interrupted_tool_batch_never_executes_until_regenerated_in_full() {
    for wire in [Wire::Completions, Wire::Responses, Wire::Anthropic] {
        let home = tempfile::tempdir().unwrap();
        let discarded =
            json!({"name":"write","arguments":{"path":"interrupted.txt","content":"never"}});
        let regenerated =
            json!({"name":"write","arguments":{"path":"complete.txt","content":"whole"}});
        let fixture = Fixture::new(
            wire,
            vec![
                json!({"calls":[discarded],"limited":true}),
                json!({"calls":[regenerated]}),
                json!({"text":"Finished."}),
            ],
        )
        .await;
        let registry = Arc::new(ToolRegistry::new());
        registry.register(rushdino_agent::tools::file_write::FileWriteTool::new(
            home.path().to_owned(),
            Arc::new(rushdino_agent::file_state::FileStateStore::default()),
        ));
        let (_, _, timing) = fixture.run(registry, 1).await.unwrap();
        assert!(!home.path().join("interrupted.txt").exists(), "{wire:?}");
        assert_eq!(
            std::fs::read_to_string(home.path().join("complete.txt")).unwrap(),
            "whole"
        );
        assert_eq!(timing.len(), 1);
        assert!(!timing[0].is_error, "{:?}", timing[0]);
    }
}

#[tokio::test]
async fn output_limit_exhaustion_fails_instead_of_completing_with_partial_text() {
    let fixture = Fixture::new(
        Wire::Completions,
        vec![json!({"text":"partial", "limited":true})],
    )
    .await;
    let error = fixture
        .run(Arc::new(ToolRegistry::new()), 0)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("incomplete"), "{error}");
    assert_eq!(fixture.script.requests.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn only_output_limits_request_continuation() {
    for reason in ["stop", "content_filter", "unknown"] {
        let fixture = Fixture::new(
            Wire::Completions,
            vec![json!({"text":"No continuation.","reason":reason})],
        )
        .await;
        let (response, _, _) = fixture.run(Arc::new(ToolRegistry::new()), 0).await.unwrap();
        assert_eq!(response.content, "No continuation.");
        assert_eq!(fixture.script.requests.lock().unwrap().len(), 1, "{reason}");
    }
}

#[tokio::test]
async fn continuation_budget_survives_tool_rounds_and_checkpoint_recovery() {
    use rushdino_agent::approval_checkpoint::{current, scope};
    let home = tempfile::tempdir().unwrap();
    let registry = Arc::new(ToolRegistry::new());
    registry.register(rushdino_agent::tools::file_write::FileWriteTool::new(
        home.path().to_owned(),
        Arc::new(rushdino_agent::file_state::FileStateStore::default()),
    ));
    let fixture = Fixture::new(
        Wire::Completions,
        vec![
            json!({"limited":true}),
            json!({"limited":true}),
            json!({"calls":[{"name":"write","arguments":{"path":"result.txt","content":"saved"}}]}),
            json!({"limited":true}),
        ],
    )
    .await;
    let (result, checkpoint) = scope(json!({}), async {
        let result = fixture.run(registry.clone(), 1).await;
        (result, current().unwrap())
    })
    .await;
    assert!(result.unwrap_err().to_string().contains("incomplete"));
    assert_eq!(fixture.script.requests.lock().unwrap().len(), 4);
    assert_eq!(
        std::fs::read_to_string(home.path().join("result.txt")).unwrap(),
        "saved"
    );
    let resumed = Fixture::new(Wire::Completions, vec![json!({"limited":true})]).await;
    let result = scope(checkpoint, resumed.run(registry, 1)).await;
    assert!(result.unwrap_err().to_string().contains("incomplete"));
    assert_eq!(
        resumed.script.requests.lock().unwrap().len(),
        1,
        "recovery cannot refill the budget"
    );
}

#[tokio::test]
async fn recovery_during_a_continuation_cannot_refill_its_durable_budget() {
    use rushdino_agent::approval_checkpoint::{bind_pool, scope, ApprovalCheckpointStore};
    for prior_tool in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&home.path().join("data.db"))
                .await
                .unwrap(),
        );
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run','assistant','running','desktop','test','p','m','now','now')")
            .execute(pool.as_ref()).await.unwrap();
        let store = ApprovalCheckpointStore::new(pool.clone());
        let checkpoint = json!({"run_id":"run"});
        store.save_chain("run", &checkpoint).await.unwrap();
        let registry = Arc::new(ToolRegistry::new());
        registry.register(rushdino_agent::tools::file_write::FileWriteTool::new(
            home.path().to_owned(),
            Arc::new(rushdino_agent::file_state::FileStateStore::default()),
        ));
        let mut replies = Vec::new();
        if prior_tool {
            replies.push(json!({"calls":[{"name":"write","arguments":{"path":"effect.txt","content":"saved"}}]}));
        }
        replies.extend([
            json!({"limited":true}),
            json!({"limited":true}),
            json!({"text":"pending"}),
        ]);
        let fixture = Fixture::new(Wire::Completions, replies).await;
        fixture
            .script
            .pause_at
            .store(if prior_tool { 3 } else { 2 }, Ordering::SeqCst);
        let saved = scope(checkpoint, bind_pool(pool, async {
            tokio::select! {
                result = fixture.run(registry.clone(), 1) => panic!("expected in-flight continuation: {result:?}"),
                _ = fixture.script.arrived.notified() => store.chain_for_run("run").await.unwrap().unwrap(),
            }
        })).await;
        let resumed = Fixture::new(Wire::Completions, vec![json!({"limited":true})]).await;
        let error = scope(saved, resumed.run(registry, 1)).await.unwrap_err();
        assert!(error.to_string().contains("incomplete"), "{error}");
        assert_eq!(
            resumed.script.requests.lock().unwrap().len(),
            1,
            "in-flight reservations survive recovery, prior_tool={prior_tool}"
        );
        assert_eq!(home.path().join("effect.txt").exists(), prior_tool);
    }
}

#[tokio::test]
async fn continuation_keeps_sent_progress_but_refuses_to_send_it_again() {
    use rushdino_agent::{
        caller::{PermissionPolicy, Turn},
        tools::{
            bash::{with_tool_execution_context, ToolExecutionContext},
            send_message::SendUserTool,
        },
    };
    for repeated_tool in [None, Some("send_user"), Some("write")] {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('run','assistant','running','desktop','test','p','m','now','now')")
            .execute(pool.as_ref()).await.unwrap();
        let progress = json!({"name":"send_user","arguments":{"text":"Checking files."}});
        let write = json!({"name":"write","arguments":{"path":"effect.txt","content":"once"}});
        let final_call = match repeated_tool {
            Some("send_user") => {
                json!({"name":"send_user","arguments":{"text":"  Checking files.\n"}})
            }
            Some(_) => write.clone(),
            None => json!({"name":"send_user","arguments":{"text":"All checks finished."}}),
        };
        let fixture = Fixture::new(
            Wire::Completions,
            vec![
                json!({"calls":[progress, write]}),
                json!({"limited":true}),
                json!({"calls":[final_call]}),
                json!({"text":""}),
            ],
        )
        .await;
        let registry = Arc::new(ToolRegistry::new());
        registry.register(SendUserTool::new(pool.clone()));
        registry.register(rushdino_agent::tools::file_write::FileWriteTool::new(
            home.path().to_owned(),
            Arc::new(rushdino_agent::file_state::FileStateStore::default()),
        ));
        let context = ToolExecutionContext {
            actor_id: "main".into(),
            session_id: None,
            conversation_id: Some("desktop".into()),
            run_id: Some("run".into()),
            delegation_depth: 0,
            workspace_override: None,
            workspace_fenced: false,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            turn: Turn::Main,
            permission_policy: PermissionPolicy::Standard,
            permission_task: None,
            ..Default::default()
        };
        let result = with_tool_execution_context(context, fixture.run(registry, 2)).await;
        if repeated_tool.is_some() {
            let error = result.expect_err("regeneration cannot repeat a completed tool");
            assert!(error.to_string().contains("incomplete"), "{error}");
        } else {
            assert_eq!(result.unwrap().0.content, "All checks finished.");
        }
        let sent: Vec<String> =
            sqlx::query_scalar("SELECT text FROM user_notifications ORDER BY rowid")
                .fetch_all(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(
            sent,
            if repeated_tool.is_some() {
                vec!["Checking files."]
            } else {
                vec!["Checking files.", "All checks finished."]
            }
        );
        assert_eq!(
            std::fs::read_to_string(home.path().join("effect.txt")).unwrap(),
            "once"
        );
    }
}

#[tokio::test]
async fn anthropic_continuation_keeps_signed_thinking_before_text_and_tool_results_paired() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("complete.txt");
    let fixture = Fixture::new(Wire::Anthropic,vec![
        json!({"text":"Before ","limited":true}),
        json!({"text":"writing.","signed":true,"calls":[{"name":"write","arguments":{"path":path,"content":"whole"}}]}),
        json!({"text":"Finished."})
    ]).await;
    let registry = Arc::new(ToolRegistry::new());
    registry.register(rushdino_agent::tools::file_write::FileWriteTool::new(
        home.path().to_owned(),
        Arc::new(rushdino_agent::file_state::FileStateStore::default()),
    ));
    let (_, _, timing) = fixture.run(registry, 1).await.unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "whole");
    assert_eq!(timing.len(), 1);
    let requests = fixture.script.requests.lock().unwrap();
    let history = requests[2]["messages"].as_array().unwrap();
    let assistant = history
        .iter()
        .find(|message| {
            message["content"]
                .as_array()
                .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_use"))
        })
        .unwrap();
    assert_eq!(
        assistant["content"][0],
        json!({"type":"thinking","thinking":"","signature":"fixture-signature"})
    );
    assert_eq!(assistant["content"][1]["text"], "Before ");
    assert_eq!(assistant["content"][2]["text"], "writing.");
    let call = assistant["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|block| block["type"] == "tool_use")
        .unwrap();
    let result = history
        .iter()
        .flat_map(|message| message["content"].as_array().into_iter().flatten())
        .find(|block| block["type"] == "tool_result")
        .unwrap();
    assert_eq!(result["tool_use_id"], call["id"]);
}
