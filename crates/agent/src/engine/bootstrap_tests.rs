use super::*;

#[test]
fn title_from_does_not_panic_on_multibyte_utf8() {
    let input = format!("a{}", "🎉".repeat(16));
    assert_eq!(title_from(&input), format!("a{}", "🎉".repeat(14)));
}

fn prompt_in(
    home: &std::path::Path,
    main_bot: Option<&crate::agent_manager::AgentTemplate>,
) -> SystemPromptParams {
    let memory = MemoryManager::new(home.to_path_buf());
    system_prompt_params(&AgentConfig::default(), &memory, vec![], vec![], main_bot, &[])
}

#[test]
fn uses_main_bot_from_db_and_ignores_legacy_core_markdown_files() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    assert!(home.path().join("MEMORY.md").exists());
    for legacy in [
        "SOUL.md",
        "IDENTITY.md",
        "USER.md",
        "AGENTS.md",
        "BOOTSTRAP.md",
        "TOOLS.md",
        "HEARTBEAT.md",
        "BOOT.md",
    ] {
        assert!(!home.path().join(legacy).exists(), "should not seed {legacy}");
    }
    std::fs::write(home.path().join("IDENTITY.md"), "Legacy Identity").unwrap();
    std::fs::write(home.path().join("SOUL.md"), "Legacy Soul").unwrap();
    std::fs::write(home.path().join("AGENTS.md"), "Legacy Agents").unwrap();
    std::fs::write(home.path().join("USER.md"), "Legacy User").unwrap();

    let main = crate::agent_manager::AgentTemplate {
        system_prompt: "Custom Dino prompt".to_owned(),
        rules: Some("Rule 1\nRule 2".to_owned()),
        ..crate::agent_manager::default_main_template()
    };
    let params = prompt_in(home.path(), Some(&main));
    assert_eq!(params.agent_prompt, "Custom Dino prompt");
    assert_eq!(params.agent_rules.as_deref(), Some("Rule 1\nRule 2"));
    assert!(params.user_preference_summary.is_none());
    assert!(!params.agent_prompt.contains("Legacy"));
    assert!(!params.agent_prompt.contains("# BOOTSTRAP.md"));
}

#[test]
fn falls_back_to_config_system_prompt_when_main_bot_is_absent_or_empty() {
    let home = tempfile::tempdir().unwrap();
    let params = prompt_in(home.path(), None);
    assert_eq!(params.agent_prompt, AgentConfig::default().system_prompt);
    assert!(params.agent_rules.is_none());
}

#[tokio::test]
async fn freshly_initialized_home_discovers_embedded_skills() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let skill_manager = SkillManager::new(home.path().join("skills"));

    let listed = resolve_skills_for_prompt(&skill_manager).await;
    assert!(listed.iter().any(|skill| {
        skill.name == "team-coordination" && skill.description.contains("team board")
    }));
    let loaded = skill_manager.load("team-coordination").unwrap();
    assert!(loaded.instructions.contains("message_agent"));
}
