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
                agents: vec![],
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
async fn legacy_delegation_policy_is_resolved_and_scoped() {
    let (_temp, tool, _registry, _session_ctx) = delegation_fixture().await;
    let mut template = tool.agent_manager.get("parasaur").unwrap();
    template.model = Some("specialist-model".into());
    let context = SessionToolContext::new(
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
    );
    for (saved_tools, current_tools, expected) in [
        (
            json!([]),
            Some("read"),
            vec!["bash", "delegate", "read", "skill_load", "skill_search"],
        ),
        (
            json!(["read", "delegate", "message"]),
            Some("read,write"),
            vec!["bash", "delegate", "read", "skill_load", "skill_search"],
        ),
        (
            json!(["read", "delegate", "message"]),
            None,
            vec!["bash", "delegate", "read", "skill_load", "skill_search"],
        ),
        (json!(["write"]), Some("edit"), vec![]),
    ] {
        template.tools = current_tools.map(str::to_owned);
        let mut old = old_continuation();
        old["allowed_tools"] = saved_tools;
        let saved: Continuation = serde_json::from_value(old).unwrap();
        let (allowed, model, _) = delegation_policy(
            &template,
            Some(&saved),
            &tool.provider,
            &tool.config,
            false,
            None,
        );
        assert_eq!(model.as_deref(), Some("specialist-model"));
        let refs: Vec<_> = allowed.iter().map(String::as_str).collect();
        let scoped = context.for_teammate(&refs);
        let mut names: Vec<_> = scoped
            .active_definitions()
            .into_iter()
            .map(|def| def.name)
            .collect();
        names.sort();
        assert_eq!(names, expected);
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

#[tokio::test]
async fn versioned_delegation_preserves_saved_policy_scope() {
    let (_temp, tool, _registry, _session_ctx) = delegation_fixture().await;
    let template = tool.agent_manager.get("parasaur").unwrap();
    let context = SessionToolContext::new(
        ["read", "bash", "delegate", "write", "edit", "web_fetch"]
            .into_iter()
            .map(|name| Arc::new(ScopeTool(name)) as Arc<dyn Tool>)
            .collect(),
    );
    for (policy, expected) in [
        (
            json!([]),
            vec!["bash", "edit", "read", "web_fetch", "write"],
        ),
        (
            json!(["read", "edit", "delegate"]),
            vec!["bash", "delegate", "edit", "read"],
        ),
    ] {
        let mut value = old_continuation();
        value["version"] = json!(1);
        value["allowed_tools"] = policy;
        value["model_override"] = json!("saved-model");
        let saved: Continuation = serde_json::from_value(value).unwrap();
        let (allowed, model, _) = delegation_policy(
            &template,
            Some(&saved),
            &tool.provider,
            &tool.config,
            false,
            None,
        );
        assert_eq!(model.as_deref(), Some("saved-model"));
        let refs: Vec<_> = allowed.iter().map(String::as_str).collect();
        let mut names: Vec<_> = context
            .for_teammate(&refs)
            .active_definitions()
            .into_iter()
            .map(|def| def.name)
            .collect();
        names.sort();
        assert_eq!(names, expected);
    }
}
