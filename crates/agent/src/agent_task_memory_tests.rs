use super::*;
use uuid::Uuid;

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(Uuid::new_v4().to_string())
}

#[test]
fn rejects_invalid_agent_name() {
    let dir = temp_dir();
    let memory = AgentTaskMemory::new(dir.clone());

    assert!(memory.append_task("../escape", "task", "outcome").is_err());
    assert!(memory.append_task("a/b", "task", "outcome").is_err());
    assert!(memory.append_task("", "task", "outcome").is_err());
}

#[test]
fn bot_memory_roundtrip_and_recent_log_cap() {
    let dir = temp_dir();
    let memory = AgentTaskMemory::new(dir.clone());

    assert!(memory.load_bot_memory("scout").is_none());
    memory
        .save_bot_memory("scout", "Prefer primary sources.")
        .unwrap();
    assert_eq!(
        memory.load_bot_memory("scout").as_deref(),
        Some("Prefer primary sources.")
    );
    assert!(memory
        .bot_memory_path("scout")
        .ends_with("agents/scout/MEMORY.md"));

    for idx in 0..5 {
        memory
            .append_task("scout", &format!("Check topic {idx}"), &"ok ".repeat(40))
            .unwrap();
    }
    let capped = memory.load_recent_task_log("scout", 180).unwrap();
    assert!(capped.chars().count() <= 180);
    assert!(capped.contains("Check topic 4"));

    let _ = fs::remove_dir_all(dir);
}
