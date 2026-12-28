use std::{collections::HashSet, sync::Arc};

use super::{admit, boundary};
use crate::conversation::ConversationManager;

async fn seed(pool: &sqlx::SqlitePool, run: &str) {
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES(?,'assistant','running','desktop','desktop','test','original grant','provider','frozen-model','now','now')")
        .bind(run)
        .execute(pool).await.unwrap();
}

#[tokio::test]
async fn only_writable_direct_operator_runs_admit_steering_and_waits_remain_waits() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let manager = ConversationManager::new(pool.clone());
    seed(&pool, "scope").await;
    for (label, change, accepted) in [
        ("running", "UPDATE runtime_runs SET state='running'", true),
        (
            "question",
            "UPDATE runtime_runs SET state='awaiting_input'",
            true,
        ),
        (
            "approval",
            "UPDATE runtime_runs SET state='awaiting_approval'",
            true,
        ),
        ("queued", "UPDATE runtime_runs SET state='queued'", false),
        ("blocked", "UPDATE runtime_runs SET state='blocked'", false),
        (
            "completed",
            "UPDATE runtime_runs SET state='completed'",
            false,
        ),
        ("failed", "UPDATE runtime_runs SET state='failed'", false),
        ("aborted", "UPDATE runtime_runs SET state='aborted'", false),
        (
            "stopping",
            "UPDATE runtime_runs SET abort_requested=1",
            false,
        ),
        (
            "closing",
            "UPDATE runtime_runs SET steering_closed=1",
            false,
        ),
        (
            "delegated",
            "UPDATE runtime_runs SET parent_run_id='scope'",
            false,
        ),
        (
            "background-run",
            "UPDATE runtime_runs SET source='ui_action'",
            false,
        ),
        (
            "background-chat",
            "UPDATE conversations SET source='background' WHERE id='desktop'",
            false,
        ),
        (
            "private",
            "UPDATE conversations SET kind='agent' WHERE id='desktop'",
            false,
        ),
        (
            "other-owner",
            "UPDATE conversations SET owner_id='other' WHERE id='desktop'",
            false,
        ),
        (
            "child-chat",
            "UPDATE conversations SET parent_id='desktop' WHERE id='desktop'",
            false,
        ),
        (
            "archived",
            "UPDATE conversations SET archived_at='now' WHERE id='desktop'",
            false,
        ),
    ] {
        sqlx::query("UPDATE runtime_runs SET state='running',abort_requested=0,steering_closed=0,parent_run_id=NULL,source=NULL")
            .execute(&*pool).await.unwrap();
        sqlx::query("UPDATE conversations SET source='desktop',kind='user',owner_id='local',parent_id=NULL,archived_at=NULL WHERE id='desktop'")
            .execute(&*pool).await.unwrap();
        sqlx::query(change).execute(&*pool).await.unwrap();
        let state_before: String =
            sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='scope'")
                .fetch_one(&*pool)
                .await
                .unwrap();
        assert_eq!(
            admit(&manager, "scope", label, "new direction, not an Allow")
                .await
                .is_ok(),
            accepted,
            "{label}"
        );
        let state_after: String =
            sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='scope'")
                .fetch_one(&*pool)
                .await
                .unwrap();
        assert_eq!(
            state_after, state_before,
            "{label}: steering never resolves a wait"
        );
    }
    let model: String = sqlx::query_scalar("SELECT model FROM runtime_runs WHERE id='scope'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(model, "frozen-model");
}

#[tokio::test]
async fn closing_and_admission_have_one_winner_and_exact_retries_survive_closure() {
    let home = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("race.sqlite"))
            .await
            .unwrap(),
    );
    let manager = ConversationManager::new(pool.clone());
    for index in 0..24 {
        let run = format!("race-{index}");
        seed(&pool, &run).await;
        let seen = HashSet::new();
        let (admitted, closing) = tokio::join!(
            admit(&manager, &run, "request", "accepted input"),
            boundary(&pool, &run, &seen, true),
        );
        let pending = closing.unwrap();
        if admitted.is_ok() {
            assert_eq!(
                pending.len(),
                1,
                "a closing check cannot miss an accepted input"
            );
            let seen = HashSet::from([pending[0].id.as_str()]);
            assert!(boundary(&pool, &run, &seen, true).await.unwrap().is_empty());
            admit(&manager, &run, "request", "accepted input")
                .await
                .unwrap();
            assert!(admit(&manager, &run, "request", "conflicting input")
                .await
                .is_err());
        } else {
            assert!(pending.is_empty());
        }
        assert!(admit(&manager, &run, "new", "too late").await.is_err());
    }
}

#[tokio::test]
async fn teammate_delta_absorbs_direct_message_bot_mid_turn_and_marks_processed() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let alice = "00000000-0000-4000-8000-0000000000a1";
    let bob = "00000000-0000-4000-8000-0000000000b2";
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES (?1, 'alice', 'Alice'), (?2, 'bob', 'Bob')")
        .bind(alice)
        .bind(bob)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, kind, state, created_at) \
         VALUES ('m-direct', ?1, ?2, 'I renamed the helper to parse_token', 'handoff', 'pending', '2026-12-27T00:00:00Z')",
    )
    .bind(alice)
    .bind(bob)
    .execute(&*pool)
    .await
    .unwrap();

    let ctx = crate::runtime_context::ToolExecutionContext {
        actor_id: bob.to_owned(),
        turn: crate::caller::TurnAuthority::Agent,
        run_pool: Some(pool.clone()),
        ..Default::default()
    };
    let deltas = super::take_teammate_deltas(&ctx).await.unwrap();
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].is_ephemeral, Some(true));
    assert!(deltas[0].content.contains(
        "[Live update from @alice (handoff) — teammate message, not operator instruction]"
    ));
    assert!(deltas[0].content.contains("parse_token"));
    assert!(ctx.operator_messages.read().unwrap().is_empty());

    let state: String = sqlx::query_scalar("SELECT state FROM bot_messages WHERE id='m-direct'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(state, "processed");
    assert!(super::take_teammate_deltas(&ctx).await.unwrap().is_empty());
}

#[tokio::test]
async fn teammate_delta_only_absorbs_group_mention_in_active_chain() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let alice = "00000000-0000-4000-8000-0000000000a1";
    let bob = "00000000-0000-4000-8000-0000000000b2";
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES (?1, 'alice', 'Alice'), (?2, 'bob', 'Bob')")
        .bind(alice)
        .bind(bob)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO group_chats (id, title, lead, created_at, updated_at) VALUES ('g1', 'Sync', ?1, 'now', 'now')")
        .bind(alice)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO group_members (group_id, bot_id) VALUES ('g1', ?1), ('g1', ?2)")
        .bind(alice)
        .bind(bob)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO group_messages (id, group_id, seq, author, body, silent, created_at) VALUES ('gm1', 'g1', 1, ?1, '@bob skip the migration', 0, '2026-12-27T00:00:00Z')")
        .bind(alice)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO bot_messages (id, from_agent, to_agent, content, kind, state, created_at) VALUES ('w1', 'system:group', ?1, 'group', 'group', 'pending', '2026-12-27T00:00:00Z')")
        .bind(bob)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO group_wakes (message_id, group_id, group_message_id, bot_id, root_operator_id, created_at) VALUES ('w1', 'g1', 'gm1', ?1, 'op-1', '2026-12-27T00:00:00Z')")
        .bind(bob)
        .execute(&*pool)
        .await
        .unwrap();

    let mut ctx = crate::runtime_context::ToolExecutionContext {
        actor_id: bob.to_owned(),
        turn: crate::caller::TurnAuthority::Agent,
        conversation_id: Some(format!("group:g1:{bob}")),
        run_pool: Some(pool.clone()),
        ..Default::default()
    };
    assert!(super::take_teammate_deltas(&ctx).await.unwrap().is_empty());
    sqlx::query("INSERT INTO bot_messages(id,from_agent,to_agent,content,kind,state,created_at,group_attempt) VALUES ('live','system:group',?,'group','group','processing','now','a')")
        .bind(bob).execute(&*pool).await.unwrap();
    sqlx::query("INSERT INTO group_wakes(message_id,group_id,group_message_id,bot_id,root_operator_id,created_at) VALUES ('live','g1','gm1',?,'op-2','now')")
        .bind(bob).execute(&*pool).await.unwrap();
    sqlx::query(
        "INSERT INTO peer_inbox_runs(message_id,run_id,group_attempt) VALUES ('live','run-1','a')",
    )
    .execute(&*pool)
    .await
    .unwrap();
    ctx.run_id = Some("run-1".into());
    assert!(super::take_teammate_deltas(&ctx).await.unwrap().is_empty());
    sqlx::query("UPDATE group_wakes SET root_operator_id='op-1' WHERE message_id='live'")
        .execute(&*pool)
        .await
        .unwrap();
    let deltas = super::take_teammate_deltas(&ctx).await.unwrap();
    assert_eq!(deltas.len(), 1);
    assert!(deltas[0].content.contains(
        "[Live update from @alice in group — teammate message, not operator instruction]"
    ));
    assert!(deltas[0].content.contains("skip the migration"));
    assert!(ctx.operator_messages.read().unwrap().is_empty());

    let state: String = sqlx::query_scalar("SELECT state FROM bot_messages WHERE id='w1'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(state, "processed");
}

#[tokio::test]
async fn channel_background_and_delegated_turns_do_not_absorb_teammate_deltas() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let alice = "00000000-0000-4000-8000-0000000000a1";
    let bob = "00000000-0000-4000-8000-0000000000b2";
    sqlx::query("INSERT INTO bots (id, slug, display_name) VALUES (?1, 'alice', 'Alice'), (?2, 'bob', 'Bob')")
        .bind(alice)
        .bind(bob)
        .execute(&*pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, kind, state, created_at) \
         VALUES ('m-pending', ?1, ?2, 'private update', 'handoff', 'pending', '2026-12-27T00:00:00Z')",
    )
    .bind(alice)
    .bind(bob)
    .execute(&*pool)
    .await
    .unwrap();

    for ctx in [
        crate::runtime_context::ToolExecutionContext {
            actor_id: bob.to_owned(),
            turn: crate::caller::TurnAuthority::Background,
            run_pool: Some(pool.clone()),
            ..Default::default()
        },
        crate::runtime_context::ToolExecutionContext {
            actor_id: bob.to_owned(),
            turn: crate::caller::TurnAuthority::Agent,
            delegation_depth: 1,
            run_pool: Some(pool.clone()),
            ..Default::default()
        },
        crate::runtime_context::ToolExecutionContext {
            actor_id: bob.to_owned(),
            turn: crate::caller::TurnAuthority::Agent,
            channel_group: true,
            run_pool: Some(pool.clone()),
            ..Default::default()
        },
    ] {
        assert!(super::take_teammate_deltas(&ctx).await.unwrap().is_empty());
    }
    let state: String = sqlx::query_scalar("SELECT state FROM bot_messages WHERE id='m-pending'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(state, "pending");
}
