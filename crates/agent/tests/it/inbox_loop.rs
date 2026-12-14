//! Two agents trading acknowledgements stop after a bounded streak, however
//! the model behaves: every agent-sent message goes through the team inbox. A sender is always
//! the agent whose run sends, and an agent reads only its own inbox.
use std::sync::Arc;

use rushdino_agent::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    runtime_context::ToolExecutionContext,
    team_inbox::TeamInbox,
};
use rushdino_common::{init::ensure_rushdino_dir_at, test_db};
use serde_json::json;

async fn test_pool(home: &std::path::Path) -> Arc<sqlx::SqlitePool> {
    ensure_rushdino_dir_at(home).unwrap();
    Arc::new(test_db::file_pool(&home.join("data.db")).await.unwrap())
}

fn context(actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.into(),
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        turn: rushdino_agent::caller::Turn::Agent,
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
    let pool = test_pool(home.path()).await;
    let agents = home.path().join("agents");
    let manager = Arc::new(AgentManager::with_pool(pool.clone(), agents));
    manager.hydrate().await.unwrap();
    for name in ["rex", "bronto"] {
        manager
            .save_bot(&rushdino_agent::AgentTemplate {
                id: name.to_owned(),
                slug: name.to_owned(),
                is_main: false,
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
            })
            .await
            .unwrap();
    }
    let rex_id = manager.resolve("rex").unwrap();
    let bronto_id = manager.resolve("bronto").unwrap();
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = TeamInbox::new(store.clone(), manager.clone());
    let send = |from: &str, to: &str| {
        let from = from.to_owned();
        let to = to.to_owned();
        let inbox = &inbox;
        async move {
            let ctx = context(&from);
            inbox
                .run(
                    &ctx,
                    json!({"action":"send","to":to,"content":"Thanks, waiting."}),
                )
                .await
                .unwrap()
        }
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
        .send(
            &rex_id,
            &bronto_id,
            "Start",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    store
        .send(
            &bronto_id,
            &rex_id,
            "On it",
            AgentMessageState::Processed,
            Some(&first.id),
        )
        .await
        .unwrap();
    for (from, to) in [
        (&bronto_id, &rex_id),
        (&rex_id, &bronto_id),
        (&bronto_id, &rex_id),
    ] {
        assert!(send(from, to).await.contains("queued"));
    }
    let held = send(&rex_id, &bronto_id).await;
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
    inbox
        .run(
            &ToolExecutionContext {
                actor_is_main: true,
                ..context(&main_id)
            },
            json!({"action":"send","to":rex_id,"content":"Status?"}),
        )
        .await
        .unwrap();
    assert!(send(&rex_id, &bronto_id).await.contains("queued"));
}

#[tokio::test]
async fn the_sender_is_the_running_agent_and_reads_only_its_own_inbox() {
    let home = tempfile::tempdir().unwrap();
    let pool = test_pool(home.path()).await;
    let agents = home.path().join("agents");
    let manager = Arc::new(AgentManager::with_pool(pool.clone(), agents));
    manager.hydrate().await.unwrap();
    for name in ["rex", "trike"] {
        manager
            .save_bot(&rushdino_agent::AgentTemplate {
                id: name.to_owned(),
                slug: name.to_owned(),
                is_main: false,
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
            })
            .await
            .unwrap();
    }
    let rex_id = manager.resolve("rex").unwrap();
    let trike_id = manager.resolve("trike").unwrap();
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = TeamInbox::new(store.clone(), manager);
    store
        .send(
            &main_id,
            &rex_id,
            "private",
            AgentMessageState::Processed,
            None,
        )
        .await
        .unwrap();

    let trike = context(&trike_id);
    assert!(inbox
        .run(&trike, json!({"action":"check","from":rex_id}))
        .await
        .is_err());
    assert!(inbox
        .run(
            &trike,
            json!({"action":"send","from":main_id,"to":rex_id,"content":"forged"})
        )
        .await
        .is_err());
    inbox
        .run(
            &trike,
            json!({"action":"send","to":rex_id,"content":"real"}),
        )
        .await
        .unwrap();
    inbox.run(&trike, json!({"action":"check"})).await.unwrap();
    let rex = store.inbox(&rex_id, true).await.unwrap();
    assert_eq!(rex.len(), 2, "trike's check must not read rex's inbox");
    assert!(rex.iter().any(|message| message.from_agent == trike_id));

    assert!(inbox
        .run(&context("ghost"), json!({"action":"check"}))
        .await
        .is_err());
}

async fn team(
    names: &[&str],
) -> (
    tempfile::TempDir,
    Arc<sqlx::SqlitePool>,
    Arc<AgentMessageStore>,
    TeamInbox,
) {
    let home = tempfile::tempdir().unwrap();
    let pool = test_pool(home.path()).await;
    let manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        home.path().join("agents"),
    ));
    manager.hydrate().await.unwrap();
    for name in names {
        manager
            .save_bot(&rushdino_agent::AgentTemplate {
                id: (*name).to_owned(),
                slug: (*name).to_owned(),
                is_main: false,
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
            })
            .await
            .unwrap();
    }
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = TeamInbox::new(store.clone(), manager);
    (home, pool, store, inbox)
}

#[tokio::test]
async fn main_woken_by_a_teammate_is_held_in_a_loop_but_not_in_the_operators_turn() {
    let (_home, pool, _store, inbox) = team(&["echo"]).await;
    let main_id = rushdino_common::bot_identity::main_id(pool.as_ref())
        .await
        .unwrap();
    let echo_id = rushdino_common::bot_identity::resolve(pool.as_ref(), "echo")
        .await
        .unwrap();
    let send = |from: &str, to: &str, turn| {
        let actor_is_main = from == main_id;
        let from = from.to_owned();
        let to = to.to_owned();
        let inbox = &inbox;
        async move {
            let ctx = ToolExecutionContext {
                turn,
                actor_is_main,
                ..context(&from)
            };
            inbox
                .run(
                    &ctx,
                    json!({"action":"send","to":to,"content":"Next round"}),
                )
                .await
                .unwrap()
        }
    };
    use rushdino_agent::caller::Turn;
    // The operator's own turn starts it; Main then answers each new message from echo with a
    // new one of its own, each time in a turn echo's message woke.
    assert!(send(&main_id, &echo_id, Turn::Main)
        .await
        .contains("queued"));
    assert!(send(&echo_id, &main_id, Turn::Agent)
        .await
        .contains("queued"));
    assert!(send(&main_id, &echo_id, Turn::Agent)
        .await
        .contains("queued"));
    assert!(send(&echo_id, &main_id, Turn::Agent)
        .await
        .contains("queued"));
    let held = send(&main_id, &echo_id, Turn::Agent).await;
    assert!(held.contains("Not delivered"), "{held}");
    assert!(held.contains("tell the operator"), "{held}");
    // The operator asking Main directly is never held.
    assert!(send(&main_id, &echo_id, Turn::Main)
        .await
        .contains("queued"));
}

#[tokio::test]
async fn parallel_sends_in_one_response_cannot_pass_the_streak_together() {
    let (_home, pool, _store, inbox) = team(&["gamma", "delta"]).await;
    let gamma = rushdino_common::bot_identity::resolve(pool.as_ref(), "gamma")
        .await
        .unwrap();
    let delta = rushdino_common::bot_identity::resolve(pool.as_ref(), "delta")
        .await
        .unwrap();
    let inbox = Arc::new(inbox);
    let sends = (0..8).map(|i| {
        let inbox = inbox.clone();
        let gamma = gamma.clone();
        let delta = delta.clone();
        tokio::spawn(async move {
            inbox
                .run(
                    &context(&gamma),
                    json!({"action":"send","to":delta,"content":format!("burst {i}")}),
                )
                .await
                .unwrap()
        })
    });
    for send in sends.collect::<Vec<_>>() {
        send.await.unwrap();
    }
    let delivered: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent=? AND state='pending'",
    )
    .bind(&gamma)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(delivered, 4, "only the streak limit gets through");
}
