use super::*;
use crate::agent_manager::AgentTemplate;
use rushdino_providers::CompletionsProvider;

async fn delegation_fixture() -> (
    tempfile::TempDir,
    DelegateToAgentTool,
    Arc<ToolRegistry>,
    Arc<SessionToolContext>,
) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().to_path_buf();
    let manager = Arc::new(AgentManager::new(dir.clone()));
    manager
        .save(&AgentTemplate {
            name: "parasaur".into(),
            description: "Specialist".into(),
            system_prompt: "Help".into(),
            icon: None,
            tools: Some("read".into()),
            skills: None,
            color: None,
            model: None,
            inbox_enabled: false,
            claim_tags: None,
            temperament: None,
            model_tier: None,
            sandbox_policy: None,
        })
        .unwrap();
    let pool = Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let conversation = Arc::new(ConversationManager::new(pool.clone()));
    let epochs = Arc::new(EpochStore::new(pool.clone()));
    epochs
        .rebind_conversation(
            "desktop",
            crate::epoch::PromptVariant::AgentTurn,
            crate::epoch::EpochSnapshot {
                layers: crate::system_prompt::PromptLayers {
                    l1_static: String::new(),
                    l2_slow: String::new(),
                    l3_fast: String::new(),
                    project_context: String::new(),
                    guidance: String::new(),
                    pinned_instructions: String::new(),
                },
                agents: vec![crate::epoch::EpochAgent {
                    name: "parasaur".into(),
                    system_prompt: "Help".into(),
                    tools: None,
                }],
                tool_digest: String::new(),
            },
        )
        .await
        .unwrap();
    let registry = Arc::new(ToolRegistry::new());
    let session_ctx = Arc::new(SessionToolContext::new(vec![]));
    let tool = DelegateToAgentTool {
        project_team: Arc::new(crate::project_team::ProjectTeam::new(pool, manager.clone())),
        agent_manager: manager,
        provider: Arc::new(Provider::Ollama(CompletionsProvider::new(
            "http://localhost:0".into(),
            "noop-model".into(),
            None,
            Some("ollama".into()),
        ))),
        config: AgentConfig::default(),
        registry: Arc::downgrade(&registry),
        session_ctx: Arc::downgrade(&session_ctx),
        skill_manager: Arc::new(crate::skill_manager::SkillManager::new(dir.join("skills"))),
        task_memory: Arc::new(AgentTaskMemory::new(dir.clone())),
        conversation,
        home_dir: dir.clone(),
        safety: crate::safety::test_safety().await,
        epochs,
        background_processes: crate::background_processes::BackgroundProcesses::new(dir.join("bg")),
        session_hook: None,
    };
    (temp, tool, registry, session_ctx)
}

#[tokio::test]
async fn interrogate_early_checkpoint_drops_teammate_tools() {
    let (_temp, tool, _registry, _session_ctx) = delegation_fixture().await;
    let lock = session_lock("parasaur");
    let _held = lock.lock().await;
    for actor in ["main", "another-teammate"] {
        let ctx = ToolExecutionContext {
            actor_id: actor.into(),
            session_id: Some("desktop".into()),
            conversation_id: Some("desktop".into()),
            run_id: None,
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            permission_policy: crate::caller::PermissionPolicy::default(),
            permission_task: None,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };
        crate::approval_checkpoint::scope(
            json!({}),
            crate::approval_checkpoint::with_call_key("0", async {
                let result = tokio::time::timeout(
                    std::time::Duration::from_millis(200),
                    with_tool_execution_context(
                        ctx,
                        tool.execute(json!({"agent_name": "parasaur", "task": "help"})),
                    ),
                )
                .await;
                assert!(
                    result.is_err(),
                    "{actor} delegation should wait on the held session lock: {result:?}"
                );
                let saved: Continuation = serde_json::from_value(
                    crate::approval_checkpoint::child_metadata().expect("reserved child metadata"),
                )
                .unwrap();
                assert_eq!(serde_json::to_value(&saved).unwrap()["version"], 1);
                assert_eq!(saved.allowed_tools, ["read", "delegate", "message"]);
                assert_eq!(
                    saved.model_override.as_deref(),
                    Some("noop-model"),
                    "caller: {actor}"
                );
            }),
        )
        .await;
    }
}

fn old_continuation() -> Value {
    json!({
        "agent": "parasaur", "task": "help", "conversation_id": "parasaur",
        "child_run_id": "child", "repository": null, "worktree": null,
        "opening_ids": [], "allowed_tools": [], "model_override": null
    })
}

struct ScopeTool(&'static str);

#[async_trait]
impl Tool for ScopeTool {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "scope fixture"
    }
    fn parameters(&self) -> Value {
        json!({})
    }
    async fn execute(&self, _: Value) -> Result<String> {
        panic!("policy checks must not execute tools")
    }
}

#[tokio::test]
async fn legacy_delegation_with_unresolved_teammate_is_not_resumed() {
    let (temp, tool, _registry, _session_ctx) = delegation_fixture().await;
    // A missing, malformed or renamed definition must fail before any child setup.
    for definition in [
        None,
        Some("invalid template"),
        Some("---\nname: renamed\n---\nHelp"),
    ] {
        let path = temp.path().join("parasaur.md");
        if let Some(definition) = definition {
            std::fs::write(path, definition).unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
        crate::approval_checkpoint::scope(json!({}), crate::approval_checkpoint::with_call_key("0", async {
            crate::approval_checkpoint::ensure_child_metadata(old_continuation());
            let error = tool.execute(json!({"agent_name": "parasaur", "task": "help"})).await.unwrap_err();
            assert!(matches!(error, AppError::Agent(ref message) if message == "saved delegation for teammate parasaur predates tool/model policy recording and the teammate can no longer be resolved, so it was not resumed"), "{error}");
            assert!(tool.conversation.get_messages("parasaur").await.unwrap().is_empty());
        })).await;
    }
}

async fn resume(tool: &DelegateToAgentTool, saved: Value) -> (Result<String>, Value) {
    let ctx = ToolExecutionContext {
        actor_id: "main".into(),
        session_id: Some("desktop".into()),
        conversation_id: Some("desktop".into()),
        run_id: None,
        delegation_depth: 0,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    };
    crate::approval_checkpoint::scope(
        json!({}),
        crate::approval_checkpoint::with_call_key("0", async {
            crate::approval_checkpoint::ensure_child_metadata(saved);
            let result = with_tool_execution_context(
                ctx,
                tool.execute(json!({"agent_name":"parasaur", "task":"help"})),
            )
            .await;
            (
                result,
                crate::approval_checkpoint::child_metadata().unwrap(),
            )
        }),
    )
    .await
}

async fn serve_scope(
    tool: &mut DelegateToAgentTool,
) -> (
    mpsc::Receiver<Value>,
    tokio::task::JoinHandle<()>,
    Arc<SessionToolContext>,
) {
    use axum::{extract::State, routing::post, Json, Router};
    let (sender, receiver) = mpsc::channel(8);
    let app = Router::new().route("/chat/completions", post(
        |State(sender): State<mpsc::Sender<Value>>, Json(request): Json<Value>| async move {
            sender.send(request).await.unwrap();
            ([ ("content-type", "text/event-stream") ],
             "data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
        }
    )).with_state(sender);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    tool.provider = Arc::new(Provider::Ollama(CompletionsProvider::new(
        format!("http://{}", listener.local_addr().unwrap()),
        "noop-model".into(),
        None,
        Some("ollama".into()),
    )));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let context = Arc::new(SessionToolContext::new(
        [
            "read",
            "bash",
            "skill_search",
            "skill_load",
            "delegate",
            "write",
            "edit",
            "web_fetch",
        ]
        .into_iter()
        .map(|name| Arc::new(ScopeTool(name)) as Arc<dyn Tool>)
        .collect(),
    ));
    tool.session_ctx = Arc::downgrade(&context);
    tool.conversation
        .create_agent_conversation_with_id("parasaur", "Specialist")
        .await
        .unwrap();
    (receiver, server, context)
}

fn request_tools(request: &Value) -> Vec<&str> {
    let mut names: Vec<_> = request["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn resumed_delegation_intersects_saved_and_current_tool_scope() {
    for (version, saved_tools, current_tools) in [
        (1, json!(["read", "edit", "delegate"]), Some("read")),
        (1, json!([]), Some("read")),
        (1, json!(["read", "delegate"]), None),
        (0, json!(["read", "delegate"]), Some("read,edit")),
        (0, json!(["read", "delegate"]), None),
    ] {
        let (_temp, mut tool, _registry, _session_ctx) = delegation_fixture().await;
        let mut template = tool.agent_manager.get("parasaur").unwrap();
        template.tools = current_tools.map(str::to_owned);
        tool.agent_manager.save(&template).unwrap();
        let (mut requests, server, _context) = serve_scope(&mut tool).await;
        let mut saved = old_continuation();
        saved["version"] = json!(version);
        saved["allowed_tools"] = saved_tools;
        let (result, _) = resume(&tool, saved).await;
        assert_eq!(result.unwrap(), "done");
        let request = requests.recv().await.unwrap();
        server.abort();
        assert_eq!(
            request_tools(&request),
            ["bash", "delegate", "read", "skill_load", "skill_search"],
            "version {version}, current {current_tools:?}"
        );
    }
}

#[tokio::test]
async fn resumed_delegation_with_disjoint_policies_stays_tool_free() {
    for version in [0, 1] {
        let (_temp, mut tool, _registry, _session_ctx) = delegation_fixture().await;
        let (mut requests, server, _context) = serve_scope(&mut tool).await;
        let mut saved = old_continuation();
        saved["version"] = json!(version);
        saved["allowed_tools"] = json!(["edit"]);
        let (result, saved) = resume(&tool, saved).await;
        assert_eq!(result.unwrap(), "done");
        let first = requests.recv().await.unwrap();
        assert!(request_tools(&first).is_empty(), "{first}");

        // Reconstruct from checkpoint JSON after the current definition becomes unrestricted.
        let mut template = tool.agent_manager.get("parasaur").unwrap();
        template.tools = None;
        tool.agent_manager.save(&template).unwrap();
        let (result, _) = resume(&tool, saved).await;
        assert_eq!(result.unwrap(), "done");
        let second = requests.recv().await.unwrap();
        server.abort();
        assert!(request_tools(&second).is_empty(), "{second}");
    }
}

#[tokio::test]
async fn legacy_delegation_without_recorded_tools_is_not_resumed() {
    let (_temp, mut tool, _registry, _session_ctx) = delegation_fixture().await;
    let (mut requests, server, _context) = serve_scope(&mut tool).await;
    let (result, _) = resume(&tool, old_continuation()).await;
    server.abort();
    let error = result.unwrap_err();
    assert!(
        matches!(error, AppError::Agent(ref message) if message == "saved delegation for teammate parasaur predates tool/model policy recording and has no recorded tool restrictions, so it was not resumed"),
        "{error}"
    );
    assert!(
        requests.try_recv().is_err(),
        "a child model request started"
    );
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(tool.conversation.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(runs, 0, "a child run started");
    assert!(tool
        .conversation
        .get_messages("parasaur")
        .await
        .unwrap()
        .is_empty());
}
