mod common;

use std::sync::Arc;

use chrono::Local;
use common::{MockModel, text_chunk, tool_chunk};
use rushdino_agent::{
    constants::DREAM_AUTHOR,
    dreaming::{DreamConfig, DreamRunner, DreamStatus, DreamStore, tools::CurateTool},
    memory::{MemoryKind, MemoryStore, MemoryTier, NewMemory},
    react_loop::ToolExecutor,
    session::SessionStore,
    tool_registry::ToolRegistry,
};
use rushdino_common::models::{Message, Role, ToolCall};
use serde_json::json;

#[tokio::test]
async fn skips_without_calling_model_when_nothing_changed() {
    let sessions = SessionStore::connect("sqlite::memory:").await.unwrap();
    let memory = MemoryStore::from_pool(sessions.pool().clone())
        .await
        .unwrap();
    let runner = DreamRunner::new(sessions, memory);

    let (model, seen) = MockModel::new(vec![]);
    let run = runner
        .run(&model, &DreamConfig::default(), None)
        .await
        .unwrap();

    assert_eq!(run.status, DreamStatus::Skipped);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn agentic_dreamer_reads_around_source_seq_verifies_feedback_and_promotes_rule() {
    let sessions = SessionStore::connect("sqlite::memory:").await.unwrap();
    let memory = MemoryStore::from_pool(sessions.pool().clone())
        .await
        .unwrap();

    // Seed continuous timeline `desktop` with earlier unrelated chat + target topic around seq 3..4
    sessions
        .append(
            "desktop",
            &[
                Message::new("m1", Role::User, "Unrelated topic 1"),
                Message::new("m2", Role::Assistant, "Reply 1"),
                Message::new(
                    "m3",
                    Role::User,
                    "Remember: always run cargo inside crates/desktop",
                ),
                Message::new("m4", Role::Assistant, "Got it, saved."),
            ],
        )
        .await
        .unwrap();

    let existing_rule = memory
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "Language",
            "Reply in Vietnamese",
        ))
        .await
        .unwrap();
    let ep1 = memory
        .save(
            NewMemory::episode(
                MemoryKind::Strategy,
                "Cargo workspace note",
                "Desktop uses own Cargo",
            )
            .with_session_id("desktop")
            .with_source_seq(3),
        )
        .await
        .unwrap();
    let ep2 = memory
        .save(
            NewMemory::episode(
                MemoryKind::Strategy,
                "Desktop fmt note",
                "User confirmed running cargo fmt inside crates/desktop",
            )
            .with_session_id("desktop")
            .with_source_seq(4),
        )
        .await
        .unwrap();

    assert_eq!(ep1.source_seq, Some(3));

    // Scripted agentic dream turn using dedicated dreaming tools (`session_read` + `memory_curate`)
    let (model, seen) = MockModel::new(vec![
        tool_chunk(
            "c1",
            "session_read",
            json!({ "action": "read_session", "session_id": "desktop", "around_seq": 3 }),
        ),
        tool_chunk(
            "c2",
            "memory_curate",
            json!({
                "action": "save",
                "tier": "rule",
                "kind": "strategy",
                "title": "Desktop Cargo commands",
                "content": "Always run cargo fmt/test/check inside crates/desktop",
                "supersedes": [ep1.id, ep2.id],
                "user_confirmed": true
            }),
        ),
        tool_chunk(
            "c3",
            "memory_curate",
            json!({
                "action": "mark_used",
                "ids": [existing_rule.id]
            }),
        ),
        text_chunk(
            "Promoted 2 desktop Cargo episodes into 1 verified rule and credited 1 active rule.",
        ),
    ]);

    let runner = DreamRunner::new(sessions.clone(), memory.clone());
    let run = runner
        .run(&model, &DreamConfig::default(), None)
        .await
        .unwrap();

    assert_eq!(run.status, DreamStatus::Completed);
    assert_eq!(run.episodes_processed, 2);
    assert_eq!(run.rules_upserted, 1);

    // Dreamer only received dedicated dreaming tools (`memory_curate` + `session_read`)
    {
        let requests = seen.lock().unwrap();
        let tool_names: Vec<&str> = requests[0]
            .tools
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(tool_names, vec!["memory_curate", "session_read"]);
        // Briefing includes exact `seq=3` anchor so dreamer can target `around_seq`
        assert!(requests[0].messages[1].content.contains("seq=3"));
    }

    assert!(memory.get(&ep1.id).await.unwrap().is_none());
    assert!(memory.get(&ep2.id).await.unwrap().is_none());
    assert_eq!(
        memory
            .get(&existing_rule.id)
            .await
            .unwrap()
            .unwrap()
            .use_count,
        1
    );

    let rules = memory.list_rules_for_bot("main", 15).await.unwrap();
    let promoted = rules
        .iter()
        .find(|r| r.title == "Desktop Cargo commands")
        .expect("promoted rule should exist");
    assert_eq!(promoted.author, DREAM_AUTHOR);
    assert_eq!(promoted.evidence_count, 2);

    let dream_store = DreamStore::from_pool(sessions.pool().clone())
        .await
        .unwrap();
    assert!(
        dream_store
            .ran_on_local_date(Local::now().date_naive())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn echo_gap_guard_downgrades_uncorroborated_dream_rule_to_episode() {
    let store = MemoryStore::connect("sqlite::memory:").await.unwrap();
    let mut reg = ToolRegistry::new();
    reg.register(Arc::new(CurateTool::new(store.clone())));

    let out = reg
        .execute(&ToolCall {
            id: "c1".into(),
            name: "memory_curate".into(),
            arguments: json!({
                "action": "save",
                "tier": "rule",
                "kind": "strategy",
                "title": "Unverified guess",
                "content": "Maybe user likes tabs over spaces"
            }),
        })
        .await;
    assert!(
        !out.is_error,
        "save should succeed as downgraded episode: {}",
        out.content
    );

    let items = store.list_active(None, None, None, 10).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].tier,
        MemoryTier::Episode,
        "uncorroborated dream rule must be downgraded to episode to prevent Echo Gap"
    );
}

#[tokio::test]
async fn ignores_running_sessions_and_picks_up_episodes_once_finished() {
    let sessions = SessionStore::connect("sqlite::memory:").await.unwrap();
    let memory = MemoryStore::from_pool(sessions.pool().clone())
        .await
        .unwrap();

    // Background task session is still running when dreaming fires
    sessions
        .append(
            "task-1",
            &[Message::new(
                "t1",
                Role::User,
                "Long running background task",
            )],
        )
        .await
        .unwrap();
    sessions.set_status("task-1", "running").await.unwrap();

    let ep = memory
        .save(
            NewMemory::episode(
                MemoryKind::Fact,
                "Task finding",
                "Found bottleneck in parser",
            )
            .with_session_id("task-1")
            .with_source_seq(1),
        )
        .await
        .unwrap();

    let runner = DreamRunner::new(sessions.clone(), memory.clone());

    // Pass 1: task-1 is running -> skipped without touching model
    let (model1, seen1) = MockModel::new(vec![]);
    let run1 = runner
        .run(&model1, &DreamConfig::default(), None)
        .await
        .unwrap();
    assert_eq!(run1.status, DreamStatus::Skipped);
    assert!(seen1.lock().unwrap().is_empty());

    // Pass 2: task-1 finishes -> episode is picked up cleanly on next dream pass
    sessions.set_status("task-1", "completed").await.unwrap();
    let (model2, seen2) = MockModel::new(vec![text_chunk("Reviewed finished task-1 finding.")]);
    let run2 = runner
        .run(&model2, &DreamConfig::default(), None)
        .await
        .unwrap();
    assert_eq!(run2.status, DreamStatus::Completed);
    assert_eq!(run2.episodes_processed, 1);
    assert!(
        seen2.lock().unwrap()[0].messages[1]
            .content
            .contains(&ep.id)
    );
}
