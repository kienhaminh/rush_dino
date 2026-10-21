//! Two agents trading acknowledgements stop after a bounded streak, however
//! the model behaves: every agent-sent message goes through `agent_inbox`.
use std::sync::Arc;

use rushdino_agent::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    tool_registry::Tool,
    tools::{
        agent_inbox::AgentInboxTool,
        bash::{with_tool_execution_context, ToolExecutionContext},
    },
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
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

#[tokio::test]
async fn a_pair_trading_messages_alone_is_held_after_the_streak() {
    let home = tempfile::tempdir().unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    let pool = Arc::new(db::init_pool(&home.path().join("data.db")).await.unwrap());
    db::run_migrations(&pool).await.unwrap();
    let agents = home.path().join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    for name in ["rex", "bronto"] {
        std::fs::write(
            agents.join(format!("{name}.md")),
            format!("---\nname: {name}\ndescription: test agent\ntools: agent_inbox\ninbox_enabled: true\n---\n\nYou are {name}."),
        )
        .unwrap();
    }
    let manager = Arc::new(AgentManager::new(agents));
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = AgentInboxTool::new(store.clone(), manager.clone());
    let send = |from: &'static str, to: &'static str| {
        let inbox = &inbox;
        with_tool_execution_context(context(from), async move {
            inbox
                .execute(json!({"action":"send","to":to,"content":"Thanks, waiting."}))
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
            .execute(json!({"action":"send","to":"rex","content":"Status?"}))
            .await
            .unwrap();
    })
    .await;
    assert!(send("rex", "bronto").await.contains("queued"));
}
