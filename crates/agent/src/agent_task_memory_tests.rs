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
        build_project_id: None,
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
    assert!(memory.load_bot_memory("scout").await.is_none());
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
        memory.load_bot_memory("scout").await.as_deref(),
        Some("Prefer RFCs.")
    );
    assert!(memory.load_bot_memory("builder").await.is_none());

    let undone = memory.undo_bot_memory("scout").await.unwrap();
    assert_eq!((undone.version, undone.source.as_str()), (3, "undo"));
    assert_eq!(
        memory.load_bot_memory("scout").await.as_deref(),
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
            .load_bot_memory("long")
            .await
            .unwrap()
            .chars()
            .count(),
        SEAT_NOTES_MAX_CHARS
    );
}

#[tokio::test]
async fn task_log_is_newest_first_within_the_cap_and_per_bot() {
    let memory = memory().await;
    for idx in 0..5 {
        memory
            .append_task(
                "scout",
                task(&format!("Check topic {idx}"), &"ok ".repeat(100)),
            )
            .await
            .unwrap();
    }
    memory
        .append_task("builder", task("Builder secret", "done"))
        .await
        .unwrap();
    let log = memory.load_recent_task_log("scout", 600).await.unwrap();
    assert!(log.chars().count() <= 600, "{log}");
    assert!(
        log.starts_with("- ") && log.lines().next().unwrap().contains("Check topic 4"),
        "{log}"
    );
    assert!(!log.contains("Check topic 0"), "{log}");
    assert!(!log.contains("Builder secret"), "{log}");
    let entry = log.lines().next().unwrap();
    assert!(
        entry.matches('o').count() < 250,
        "outcome cut to 200 chars: {entry}"
    );
}
