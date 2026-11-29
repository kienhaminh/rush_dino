//! Two agents trading acknowledgements stop after a bounded streak, however
//! the model behaves: every agent-sent message goes through the team inbox. A sender is always
//! the agent whose run sends, and an agent reads only its own inbox.
use std::sync::Arc;

use rushdino_agent::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    team_inbox::TeamInbox,
    runtime_context::{with_tool_execution_context, ToolExecutionContext},
};
use rushdino_common::{db, init::ensure_rushdino_dir_at};
use serde_json::json;

fn context(actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.into(),
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        turn: rushdino_agent::caller::Turn::Agent,
        permission_policy: rushdino_agent::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        workspace_fenced: false,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_pair_trading_messages_alone_is_held_after_the_streak() {
    let home = tempfile::tempdir().unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    let pool = Arc::new(db::init_pool(&home.path().join("data.db")).await.unwrap());
    db::run_migrations(&pool).await.unwrap();
    let agents = home.path().join("agents");
    let manager = Arc::new(AgentManager::with_pool(pool.clone(), agents));
    for name in ["rex", "bronto"] {
        manager
            .save_bot(&rushdino_agent::AgentTemplate {
                name: name.to_owned(),
                display_name: None,
                description: "test agent".to_owned(),
                system_prompt: format!("You are {name}."),
                rules: None,
                icon: None,
                tools: Some("bash, read".to_owned()),
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled: true,
                claim_tags: None,
                temperament: None,
                owns: None,
                anti_jobs: None,
                oversight: None,
                proof_requirements: None,
                space_owner: None,
                space_id: None,
                space_lead: false,
                sandbox_policy: None,
            })
            .await
            .unwrap();
    }
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = TeamInbox::new(store.clone(), manager.clone());
    let send = |from: &'static str, to: &'static str| {
        let inbox = &inbox;
        with_tool_execution_context(context(from), async move {
            inbox
                .run(json!({"action":"send","to":to,"content":"Thanks, waiting."}))
                .await
                .unwrap()
        })
    };
    let states = || async {
        sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT state, failure_reason FROM agent_messages \
             WHERE reply_to_message_id IS NULL ORDER BY rowid",
        )
        .fetch_all(pool.as_ref())
        .await
        .unwrap()
    };

    // A dispatcher reply in between is the conversation itself, not a new message.
    let first = store
        .send("rex", "bronto", "Start", AgentMessageState::Pending, None)
        .await
        .unwrap();
    store
        .send(
            "bronto",
            "rex",
            "On it",
            AgentMessageState::Processed,
            Some(&first.id),
        )
        .await
        .unwrap();
    for (from, to) in [("bronto", "rex"), ("rex", "bronto"), ("bronto", "rex")] {
        assert!(send(from, to).await.contains("queued"));
    }
    let held = send("rex", "bronto").await;
    assert!(held.contains("Not delivered"), "{held}");
    assert!(held.contains("automatically"), "{held}");

    let rows = states().await;
    assert_eq!(rows.len(), 5);
    assert!(rows[..4].iter().all(|(state, _)| state == "pending"));
    let (state, reason) = &rows[4];
    assert_eq!(state, "failed");
    assert!(
        reason.as_deref().unwrap_or("").contains("loop"),
        "{reason:?}"
    );

    // Someone else joining the conversation starts a new streak.
    with_tool_execution_context(context("main"), async {
        inbox
            .run(json!({"action":"send","to":"rex","content":"Status?"}))
            .await
            .unwrap();
    })
    .await;
    assert!(send("rex", "bronto").await.contains("queued"));
}

#[tokio::test]
async fn the_sender_is_the_running_agent_and_reads_only_its_own_inbox() {
    let home = tempfile::tempdir().unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    let pool = Arc::new(db::init_pool(&home.path().join("data.db")).await.unwrap());
    db::run_migrations(&pool).await.unwrap();
    let agents = home.path().join("agents");
    let manager = Arc::new(AgentManager::with_pool(pool.clone(), agents));
    for name in ["rex", "trike"] {
        manager
            .save_bot(&rushdino_agent::AgentTemplate {
                name: name.to_owned(),
                display_name: None,
                description: "test agent".to_owned(),
                system_prompt: format!("You are {name}."),
                rules: None,
                icon: None,
                tools: Some("bash, read".to_owned()),
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled: false,
                claim_tags: None,
                temperament: None,
                owns: None,
                anti_jobs: None,
                oversight: None,
                proof_requirements: None,
                space_owner: None,
                space_id: None,
                space_lead: false,
                sandbox_policy: None,
            })
            .await
            .unwrap();
    }
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = TeamInbox::new(store.clone(), manager);
    store
        .send("main", "rex", "private", AgentMessageState::Processed, None)
        .await
        .unwrap();

    with_tool_execution_context(context("trike"), async {
        assert!(inbox
            .run(json!({"action":"check","from":"rex"}))
            .await
            .is_err());
        assert!(inbox
            .run(json!({"action":"send","from":"main","to":"rex","content":"forged"}))
            .await
            .is_err());
        inbox
            .run(json!({"action":"send","to":"rex","content":"real"}))
            .await
            .unwrap();
        inbox.run(json!({"action":"check"})).await.unwrap();
    })
    .await;
    let rex = store.inbox("rex", true).await.unwrap();
    assert_eq!(rex.len(), 2, "trike's check must not read rex's inbox");
    assert!(rex.iter().any(|message| message.from_agent == "trike"));

    with_tool_execution_context(context("ghost"), async {
        assert!(inbox.run(json!({"action":"check"})).await.is_err());
    })
    .await;
}
