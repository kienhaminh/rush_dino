use super::*;
use crate::agent_manager::AgentTemplate;
use rushdino_providers::CompletionsProvider;

#[tokio::test]
async fn interrogate_early_checkpoint_drops_teammate_tools() {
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
