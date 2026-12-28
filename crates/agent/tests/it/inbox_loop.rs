//! Two agents trading acknowledgements stop after a bounded streak, however
//! the model behaves: every agent-sent message goes through the team inbox. A sender is always
//! the agent whose run sends, and an agent reads only its own inbox.
use std::sync::Arc;

use rushdino_agent::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    runtime_context::ToolExecutionContext,
    team_inbox::{SendAgentMessageInput, TeamInbox},
};
use rushdino_common::{init::ensure_rushdino_dir_at, test_db};
use serde_json::json;

async fn test_pool(home: &std::path::Path) -> Arc<sqlx::SqlitePool> {
    ensure_rushdino_dir_at(home).unwrap();
    Arc::new(test_db::file_pool(&home.join("data.db")).await.unwrap())
}

fn message(to: &str, content: &str) -> SendAgentMessageInput {
    SendAgentMessageInput {
        to: to.to_owned(),
        content: content.to_owned(),
        ..Default::default()
    }
}

async fn send_text(
    inbox: &TeamInbox,
    ctx: &ToolExecutionContext,
    to: &str,
    content: &str,
) -> String {
    let result = inbox.send_message(ctx, message(to, content)).await.unwrap();
    result
        .blocked_reason
        .unwrap_or_else(|| result.status.to_owned())
}

fn context(actor: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.into(),
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: 0,
        turn: rushdino_agent::caller::TurnAuthority::Agent,
        workspace_override: None,
        space_binding: rushdino_agent::SpaceBinding::None,
        root_run_id: None,
        root_chat: None,
        trigger: Default::default(),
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
                team_role: None,
                description: "test agent".to_owned(),
                system_prompt: format!("You are {name}."),
                icon: None,
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled: true,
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
            send_text(inbox, &ctx, &to, "Thanks, waiting.").await
        }
    };
    let states = || async {
        sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT state, failure_reason FROM bot_messages \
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
        (&rex_id, &bronto_id),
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
    assert_eq!(rows.len(), 9);
    assert!(rows[..8].iter().all(|(state, _)| state == "pending"));
    let (state, reason) = &rows[8];
    assert_eq!(state, "failed");
    assert!(
        reason.as_deref().unwrap_or("").contains("loop"),
        "{reason:?}"
    );

    // Someone else joining the conversation starts a new streak.
    inbox
        .send_message(
            &ToolExecutionContext {
                actor_is_main: true,
                ..context(&main_id)
            },
            message(&rex_id, "Status?"),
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
                team_role: None,
                description: "test agent".to_owned(),
                system_prompt: format!("You are {name}."),
                icon: None,
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled: false,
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
    assert!(
        serde_json::from_value::<rushdino_agent::tools::message_bot::MessageBotArgs>(
            json!({"from":main_id, "to":rex_id, "content":"forged"})
        )
        .is_err()
    );
    inbox
        .send_message(&trike, message(&rex_id, "real"))
        .await
        .unwrap();
    assert_eq!(inbox.check(&trike).await.unwrap(), "No unread messages.");
    let rex = store.inbox(&rex_id, true).await.unwrap();
    assert_eq!(rex.len(), 2, "trike's check must not read rex's inbox");
    assert!(rex.iter().any(|message| message.from_agent == trike_id));

    assert!(inbox.check(&context("ghost")).await.is_err());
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
                team_role: None,
                description: "test agent".to_owned(),
                system_prompt: format!("You are {name}."),
                icon: None,
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled: true,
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
            send_text(inbox, &ctx, &to, "Next round").await
        }
    };
    use rushdino_agent::caller::TurnAuthority;
    // The operator's own turn starts it; Main then answers each new message from echo with a
    // new one of its own, each time in a turn echo's message woke.
    assert!(send(&main_id, &echo_id, TurnAuthority::Operator)
        .await
        .contains("queued"));
    for round in 0..7 {
        let (from, to) = if round % 2 == 0 {
            (&echo_id, &main_id)
        } else {
            (&main_id, &echo_id)
        };
        assert!(send(from, to, TurnAuthority::Agent)
            .await
            .contains("queued"));
    }
    let held = send(&main_id, &echo_id, TurnAuthority::Agent).await;
    assert!(held.contains("Not delivered"), "{held}");
    assert!(
        held.contains("goes back to its sender automatically"),
        "{held}"
    );
    // Direct operator turns can restart the exchange from either side.
    assert!(send(&main_id, &echo_id, TurnAuthority::Operator)
        .await
        .contains("queued"));
    assert!(send(&echo_id, &main_id, TurnAuthority::Operator)
        .await
        .contains("queued"));
    assert!(send(&echo_id, &main_id, TurnAuthority::Agent)
        .await
        .contains("Not delivered"));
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
    let sends = (0..12).map(|i| {
        let inbox = inbox.clone();
        let gamma = gamma.clone();
        let delta = delta.clone();
        tokio::spawn(async move {
            inbox
                .send_message(&context(&gamma), message(&delta, &format!("burst {i}")))
                .await
                .unwrap()
        })
    });
    for send in sends.collect::<Vec<_>>() {
        send.await.unwrap();
    }
    let delivered: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM bot_messages WHERE from_agent=? AND state='pending'",
    )
    .bind(&gamma)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(delivered, 8, "only the streak limit gets through");
}
