//! Failure modes: a bot id that escapes its scope, a save that overwrites the text it replaces
//! (no undo), an undo that loses history, and a task log that crowds a turn or leaks to another
//! bot.
use super::*;

async fn memory() -> AgentTaskMemory {
    AgentTaskMemory::new(Arc::new(
        rushdino_common::test_db::memory_pool().await.unwrap(),
    ))
}

fn task<'a>(task: &'a str, outcome: &'a str) -> TaskEntry<'a> {
    TaskEntry {
        mission_id: Some("m1"),
        space_id: None,
        task,
        outcome,
    }
}

#[tokio::test]
async fn rejects_invalid_agent_name() {
    let memory = memory().await;
    for name in ["../escape", "a/b", "", ".hidden", "a\nb"] {
        assert!(
            memory.append_task(name, task("t", "o")).await.is_err(),
            "{name:?}"
        );
        assert!(memory.save_bot_memory(name, "x", "operator").await.is_err());
    }
}

#[tokio::test]
async fn each_save_is_a_version_and_undo_restores_the_one_before() {
    let memory = memory().await;
    assert!(memory.current_seat_note("scout").await.unwrap().is_none());
    memory
        .save_bot_memory("scout", "Prefer primary sources.", "operator")
        .await
        .unwrap();
    let second = memory
        .save_bot_memory("scout", "Prefer RFCs.", "operator")
        .await
        .unwrap();
    assert_eq!(second.version, 2);
    assert_eq!(
        memory
            .current_seat_note("scout")
            .await
            .unwrap()
            .map(|note| note.text)
            .as_deref(),
        Some("Prefer RFCs.")
    );
    assert!(memory.current_seat_note("builder").await.unwrap().is_none());

    let undone = memory.undo_bot_memory("scout").await.unwrap();
    assert_eq!((undone.version, undone.source.as_str()), (3, "undo"));
    assert_eq!(
        memory
            .current_seat_note("scout")
            .await
            .unwrap()
            .map(|note| note.text)
            .as_deref(),
        Some("Prefer primary sources.")
    );
    let texts: Vec<String> = memory
        .seat_notes("scout")
        .await
        .unwrap()
        .into_iter()
        .map(|version| version.text)
        .collect();
    assert_eq!(
        texts,
        [
            "Prefer primary sources.",
            "Prefer RFCs.",
            "Prefer primary sources."
        ]
    );
    assert!(memory.undo_bot_memory("builder").await.is_err());

    memory
        .save_bot_memory("long", &"n".repeat(5000), "operator")
        .await
        .unwrap();
    assert_eq!(
        memory
            .current_seat_note("long")
            .await
            .unwrap()
            .unwrap()
            .text
            .len(),
        5000
    );
}

#[tokio::test]
async fn task_log_bounds_each_field_before_storage() {
    let memory = memory().await;
    memory
        .append_task("scout", task(&"á".repeat(500), &"a".repeat(500)))
        .await
        .unwrap();
    let lengths: (i64, i64) = sqlx::query_as(
        "SELECT length(task),length(outcome) FROM bot_task_log WHERE bot_id='scout'",
    )
    .fetch_one(memory.pool.as_ref())
    .await
    .unwrap();
    assert_eq!(lengths, (200, 200));
}
