use super::*;

#[test]
fn title_from_does_not_panic_on_multibyte_utf8() {
    let input = format!("a{}", "🎉".repeat(16));
    assert_eq!(title_from(&input), format!("a{}", "🎉".repeat(14)));
}

#[test]
fn uses_main_bot_from_db_and_ignores_legacy_core_markdown_files() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    for legacy in [
        "MEMORY.md",
        "SOUL.md",
        "IDENTITY.md",
        "USER.md",
        "AGENTS.md",
        "BOOTSTRAP.md",
        "TOOLS.md",
        "HEARTBEAT.md",
        "BOOT.md",
    ] {
        assert!(
            !home.path().join(legacy).exists(),
            "should not seed {legacy}"
        );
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
    assert_eq!(
        crate::system_prompt::bot_prompt(&main),
        "You are Dino.\n\nCustom Dino prompt"
    );
    let prompt = runtime_prompt(&main);
    assert!(prompt.starts_with("You are Dino.\n\nCustom Dino prompt"));
    assert!(prompt.contains("Rule 1\nRule 2"));
    assert!(!prompt.contains("Legacy"));
}

#[test]
fn empty_personality_keeps_the_live_name_and_assigned_skills_stay_out_of_the_prefix() {
    let mut bot = crate::agent_manager::default_main_template();
    bot.system_prompt.clear();
    bot.display_name = Some("Hà".into());
    let expected = runtime_prompt(&bot);
    assert!(expected.starts_with("You are Hà."));
    assert!(!expected.contains("Dino"));
    bot.skills = Some("long-skill,".repeat(500));
    bot.description = "Internal directory description".into();
    assert_eq!(expected, runtime_prompt(&bot));
    assert!(rushdino_providers::estimate_tokens(&expected) < 200);
}

#[tokio::test]
async fn freshly_initialized_home_discovers_embedded_skills() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let skill_manager = crate::skill_manager::SkillManager::new(home.path().join("skills"));

    let listed = skill_manager.list().unwrap();
    assert!(listed.iter().any(|skill| {
        skill.name == "cli-delegation" && skill.description.contains("coding agent")
    }));
    let loaded = skill_manager.load("cli-delegation").unwrap();
    assert!(loaded.instructions.contains("verify claims"));
}

#[tokio::test]
async fn current_work_is_ephemeral_and_tracks_only_the_bots_open_assignments() {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("db"))
        .await
        .unwrap();
    for (id, owner, status) in [
        ("first", "a", "in_progress"),
        ("waiting", "a", "blocked"),
        ("reviewing", "a", "review"),
        ("finished", "a", "done"),
        ("another", "b", "in_progress"),
    ] {
        sqlx::query("INSERT INTO bot_tasks(id,title,assigned_agent,status,created_at,updated_at) VALUES (?1,?1,?2,?3,'now','now')")
            .bind(id).bind(owner).bind(status).execute(&pool).await.unwrap();
    }
    let msg = current_work(&pool, "a").await.unwrap().unwrap();
    assert_eq!(msg.is_ephemeral, Some(true));
    for title in ["first", "waiting", "reviewing"] {
        assert!(msg.content.contains(title));
    }
    assert!(!msg.content.contains("another") && !msg.content.contains("finished"));
    sqlx::query("UPDATE bot_tasks SET status='done' WHERE assigned_agent='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(current_work(&pool, "a").await.unwrap().is_none());
}
