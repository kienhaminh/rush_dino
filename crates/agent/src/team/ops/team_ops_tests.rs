use super::*;

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rushdino-team-ops-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp agents dir");
    dir
}

fn persist_input(name: &str, description: &str) -> PersistTeammateInput {
    PersistTeammateInput {
        name: name.to_owned(),
        description: Some(description.to_owned()),
        system_prompt: Some("Check your work.".to_owned()),
        icon: Some("📊".to_owned()),
        data_capable: true,
        ..PersistTeammateInput::default()
    }
}

// Ways a temperament can go wrong, written before the tests:
// - a teammate created without a chosen one has none, or gets a different one each time;
// - an update of another field drops it, or a later update quietly replaces it;
// - a multi-line value writes extra keys into the front-matter;
// - a teammate saved before temperaments existed is given one by an unrelated update, or can never be given one;
// - the value does not survive a save and reload.

#[test]
fn an_assigned_temperament_never_changes_and_bad_lines_are_rejected() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    let mut first = persist_input("scout", "Finds sources");
    first.temperament = Some("curious".to_owned());
    persist_teammate(&manager, first).unwrap();

    let mut other_field = persist_input("scout", "Finds better sources");
    other_field.system_prompt = None;
    let kept = persist_teammate(&manager, other_field).unwrap();
    assert_eq!(
        kept.temperament.as_deref(),
        Some("curious"),
        "an update that names none keeps it"
    );

    let mut same = persist_input("scout", "Finds better sources");
    same.temperament = Some(" curious ".to_owned());
    assert_eq!(
        persist_teammate(&manager, same)
            .unwrap()
            .temperament
            .as_deref(),
        Some("curious"),
        "asking for the same one is harmless"
    );

    let mut changed = persist_input("scout", "Finds even better sources");
    changed.temperament = Some("shy".to_owned());
    let refusal = persist_teammate(&manager, changed).unwrap_err().to_string();
    assert!(
        refusal.contains("never changes") && refusal.contains("system_prompt"),
        "{refusal}"
    );

    for bad in [
        "",
        "   ",
        "two\nlines",
        "eager\ninbox_enabled: true",
        &"x".repeat(81),
    ] {
        let mut input = persist_input("scout", "Finds better sources");
        input.temperament = Some(bad.to_owned());
        assert!(persist_teammate(&manager, input).is_err(), "{bad:?}");
    }
    let after = manager.get("scout").unwrap();
    assert_eq!(after.temperament.as_deref(), Some("curious"));
    assert_eq!(
        after.description, "Finds better sources",
        "a refused change writes nothing"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// Ways a model tier can go wrong: an unknown tier is stored; an update that names none drops it;
// a refused change still writes; a new agent gets a tier nobody chose, which would silently move it
// off the chat model.

#[tokio::test]
async fn assignments_run_on_the_teammates_configured_tier() {
    let dir = tempfile::tempdir().unwrap();
    let manager = AgentManager::new(dir.path().to_owned());
    let pool = std::sync::Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let messages = AgentMessageStore::new(pool.clone());
    let conversations = ConversationManager::new(pool);
    for (configured, expected) in [
        (None, None),
        (Some("balanced"), Some("balanced")),
        (Some("deep"), Some("deep")),
    ] {
        let mut input = persist_input("scout", "Finds sources");
        input.model_tier = configured.map(str::to_owned);
        persist_teammate(&manager, input).unwrap();
        let record = assign_work(
            &manager,
            &messages,
            &conversations,
            AssignWorkInput {
                agent_id: "scout".into(),
                message: "task".into(),
            },
            "test-profile",
            "test-model",
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            messages
                .get(&record.assignment_id)
                .await
                .unwrap()
                .unwrap()
                .assignment_tier
                .as_deref(),
            expected,
            "{configured:?}"
        );
    }
}

#[test]
fn persist_teammate_preserves_description_and_clears_optional_fields() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let mut initial = persist_input("reviewer", "Reviews diffs");
    initial.system_prompt = Some("Audit PR diffs only".to_owned());
    let saved = persist_teammate(&manager, initial).unwrap();
    assert_eq!(saved.system_prompt, "Audit PR diffs only");
    assert!(saved.team_role.is_none());

    let mut update = persist_input("reviewer", "Reviews code diffs");
    update.system_prompt = None;
    let kept = persist_teammate(&manager, update).unwrap();
    assert_eq!(kept.system_prompt, saved.system_prompt);
    assert_eq!(
        crate::system_prompt::bot_prompt(&kept),
        crate::system_prompt::bot_prompt(&saved)
    );

    let partial = persist_teammate(
        &manager,
        PersistTeammateInput {
            name: "reviewer".to_owned(),
            description: None,
            effort: Some("high".to_owned()),
            ..PersistTeammateInput::default()
        },
    )
    .unwrap();
    assert_eq!(partial.description, "Reviews code diffs");
    assert_eq!(partial.system_prompt, "Audit PR diffs only");

    // Passing empty strings explicitly clears optional text fields (model_tier still rejects "").
    let cleared = persist_teammate(
        &manager,
        PersistTeammateInput {
            name: "reviewer".to_owned(),
            system_prompt: Some(String::new()),
            avatar: Some(BotAvatarSpec {
                shape: "Pebble".to_owned(),
                expression: "Happy".to_owned(),
                color: "Blue".to_owned(),
            }),
            ..PersistTeammateInput::default()
        },
    )
    .unwrap();
    assert!(cleared.system_prompt.is_empty());
    assert_eq!(
        cleared.avatar,
        Some(BotAvatarSpec {
            shape: "pebble".to_owned(),
            expression: "happy".to_owned(),
            color: "blue".to_owned(),
        })
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editing_a_legacy_profile_only_validates_changed_fields() {
    let dir = tempfile::tempdir().unwrap();
    let manager = AgentManager::new(dir.path().to_owned());
    let mut bot = persist_teammate(&manager, persist_input("minh", "Reviews media")).unwrap();
    bot.team_role = Some("Minh – Trưởng nhóm Media".into());
    bot.system_prompt = "# Environment\n\nLegacy text.".into();
    manager.save(&bot).unwrap();

    let edit = PersistTeammateInput {
        name: bot.id.clone(),
        team_role: bot.team_role.clone(),
        system_prompt: Some(bot.system_prompt.clone()),
        description: Some("Reviews video".into()),
        ..Default::default()
    };
    let saved = persist_teammate(&manager, edit.clone()).unwrap();
    assert_eq!(saved.team_role, bot.team_role);
    assert_eq!(saved.system_prompt, bot.system_prompt);
    assert_eq!(saved.description, "Reviews video");
    let invalid = PersistTeammateInput {
        team_role: Some("Minh – Editor".into()),
        ..edit
    };
    assert!(persist_teammate(&manager, invalid).is_err());
    assert_eq!(manager.get(&bot.id).unwrap(), saved);
}

// Ways a new bot's color can go wrong: two bots share a color while others are free; an
// update recolors an existing bot; a chosen avatar is overridden; a bot without an avatar
// changes shape or face when it gets one.
#[test]
fn new_bots_take_a_color_no_other_bot_shows_and_keep_it() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let mut main = persist_input("main", "Primary bot");
    main.avatar = Some(BotAvatarSpec {
        shape: "circle".to_owned(),
        expression: "happy".to_owned(),
        color: "amber".to_owned(),
    });
    persist_teammate(&manager, main).unwrap();

    let mut colors = vec!["amber".to_owned()];
    let mut pairs = std::collections::HashSet::from([("circle".to_owned(), "amber".to_owned())]);
    for ix in 0..200 {
        let bot = persist_teammate(&manager, persist_input(&format!("bot-{ix}"), "Helps")).unwrap();
        let avatar = bot.avatar.expect("a new bot gets an avatar");
        if ix < 15 {
            assert!(
                !colors.contains(&avatar.color),
                "{} reused {}",
                bot.id,
                avatar.color
            );
        }
        assert!(
            pairs.insert((avatar.shape.clone(), avatar.color.clone())),
            "{} reused a pair",
            bot.id
        );
        assert_eq!(
            crate::agent_manager::validate_avatar(&avatar).unwrap(),
            avatar
        );
        colors.push(avatar.color);
    }

    let before = manager.get("bot-0").unwrap().avatar;
    let updated = persist_teammate(&manager, persist_input("bot-0", "Still helps")).unwrap();
    assert_eq!(updated.avatar, before, "an update keeps the color");

    let mut chosen = persist_input("chosen", "Picked its own");
    chosen.avatar = Some(BotAvatarSpec {
        shape: "circle".to_owned(),
        expression: "shy".to_owned(),
        color: "amber".to_owned(),
    });
    assert_eq!(
        persist_teammate(&manager, chosen)
            .unwrap()
            .avatar
            .unwrap()
            .color,
        "amber"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newly_created_bots_inherit_unless_tier_or_model_given() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let plain =
        persist_teammate(&manager, persist_input("plain-bot", "Default model bot")).unwrap();
    assert_eq!(plain.model, None);
    assert_eq!(plain.model_tier, None);

    let mut tiered = persist_input("tiered-bot", "Uses explicit tier");
    tiered.model_tier = Some("deep".to_owned());
    let saved_tiered = persist_teammate(&manager, tiered).unwrap();
    assert_eq!(saved_tiered.model, None);
    assert_eq!(saved_tiered.model_tier.as_deref(), Some("deep"));

    let mut custom = persist_input("custom-bot", "Uses explicit model");
    custom.model = Some("claude-opus-5-5".to_owned());
    let saved_custom = persist_teammate(&manager, custom).unwrap();
    assert_eq!(saved_custom.model.as_deref(), Some("claude-opus-5-5"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bot_effort_and_profile_id_persist_update_clear_and_reject_invalid() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let mut created = persist_input("thinker", "Deep thinking bot");
    created.profile_id = Some("openai-main".to_owned());
    created.model = Some("gpt-6.2-sol".to_owned());
    created.effort = Some("high".to_owned());
    let saved = persist_teammate(&manager, created).unwrap();
    assert_eq!(saved.profile_id.as_deref(), Some("openai-main"));
    assert_eq!(saved.model.as_deref(), Some("gpt-6.2-sol"));
    assert_eq!(
        saved.effort,
        Some(rushdino_providers::types::ThinkingLevel::High)
    );

    // Unrelated update keeps effort and profile_id.
    let kept = persist_teammate(&manager, persist_input("thinker", "Updated role")).unwrap();
    assert_eq!(kept.profile_id.as_deref(), Some("openai-main"));
    assert_eq!(
        kept.effort,
        Some(rushdino_providers::types::ThinkingLevel::High)
    );

    // Clearing effort via "default" or "" resets to None, and invalid effort is rejected.
    let mut bad = persist_input("thinker", "Updated role");
    bad.effort = Some("ultra".to_owned());
    assert!(persist_teammate(&manager, bad).is_err());

    let mut cleared = persist_input("thinker", "Updated role");
    cleared.effort = Some("default".to_owned());
    cleared.model = Some("".to_owned());
    let after_clear = persist_teammate(&manager, cleared).unwrap();
    assert_eq!(after_clear.effort, None);
    assert_eq!(after_clear.model, None);
    assert_eq!(after_clear.profile_id, None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn agent_caller_assign_propagates_mission_and_context() {
    let dir = temp_dir();
    let pool = std::sync::Arc::new(
        rushdino_common::test_db::file_pool(&dir.join("data.db"))
            .await
            .unwrap(),
    );
    let manager = AgentManager::with_pool(pool.clone(), dir.join("agents"));
    let messages = crate::agent_message_store::AgentMessageStore::new(pool.clone());
    let conversations = crate::conversation::ConversationManager::new(pool.clone());
    persist_teammate(&manager, persist_input("alice", "Alice role")).unwrap();
    persist_teammate(&manager, persist_input("bob", "Bob role")).unwrap();

    let ctx = crate::runtime_context::ToolExecutionContext {
        actor_id: manager.resolve("alice").unwrap(),
        conversation_id: Some("inbox-alice-m1".to_owned()),
        run_id: Some("run-alice".to_owned()),
        root_run_id: Some("root-run-1".to_owned()),
        mission_id: Some("mission-1".to_owned()),
        hop_count: 1,
        ..Default::default()
    };

    let assigned = assign_work(
        &manager,
        &messages,
        &conversations,
        AssignWorkInput {
            agent_id: "bob".to_owned(),
            message: "Check tests".to_owned(),
        },
        "openai",
        "gpt-5",
        Some(&ctx),
    )
    .await
    .unwrap();
    assert_eq!(assigned.from, ctx.actor_id);
    let inbox = messages
        .list_page(10, None, Some(&manager.resolve("bob").unwrap()), None, None)
        .await
        .unwrap();
    let msg = inbox
        .iter()
        .find(|m| m.id == assigned.assignment_id)
        .unwrap();
    assert_eq!(msg.mission_id.as_deref(), Some("mission-1"));
    assert_eq!(msg.hop_count, 2);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn loading_bots_saved_without_avatars_stores_distinct_ones_and_survives_reload() {
    let dir = temp_dir();
    let pool = std::sync::Arc::new(
        rushdino_common::test_db::file_pool(&dir.join("data.db"))
            .await
            .unwrap(),
    );
    let manager = AgentManager::with_pool(pool.clone(), dir.join("agents"));
    // Bots from before stored avatars: saved with none.
    for id in ["alice", "bob", "carol"] {
        let mut template = persist_teammate_async(&manager, persist_input(id, "Helps"))
            .await
            .unwrap();
        template.avatar = None;
        manager.save_bot(&template).await.unwrap();
    }

    let reloaded = AgentManager::with_pool(pool.clone(), dir.join("agents"));
    reloaded.hydrate().await.unwrap();
    let mut colors = vec!["blue".to_owned()];
    for id in ["alice", "bob", "carol"] {
        let avatar = reloaded.get(id).unwrap().avatar.expect("stored on load");
        assert!(
            !colors.contains(&avatar.color),
            "{id} reused {}",
            avatar.color
        );
        colors.push(avatar.color);
    }

    let again = AgentManager::with_pool(pool.clone(), dir.join("agents"));
    again.hydrate().await.unwrap();
    for id in ["alice", "bob", "carol"] {
        assert_eq!(
            again.get(id).unwrap().avatar,
            reloaded.get(id).unwrap().avatar
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn concurrent_managers_allocate_from_the_committed_roster() {
    let dir = tempfile::tempdir().unwrap();
    let pool = std::sync::Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("team.db"))
            .await
            .unwrap(),
    );
    let mut managers = Vec::new();
    for _ in 0..32 {
        let manager = AgentManager::with_pool(pool.clone(), dir.path().join("agents"));
        manager.hydrate().await.unwrap();
        managers.push(manager);
    }
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(32));
    let mut tasks = Vec::new();
    for (i, manager) in managers.into_iter().enumerate() {
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            let mut input = persist_input(&format!("peer-{i}"), "Helps");
            input.create = true;
            let saved = persist_teammate_async(&manager, input).await.unwrap();
            assert_eq!(manager.get(&saved.id).unwrap().avatar, saved.avatar);
            saved.avatar.unwrap()
        }));
    }
    let mut pairs = std::collections::HashSet::new();
    for task in tasks {
        let avatar = task.await.unwrap();
        assert!(pairs.insert((avatar.shape, avatar.color)));
    }
    assert_eq!(pairs.len(), 32);
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT avatar_json FROM bots WHERE slug LIKE 'peer-%'")
            .fetch_all(pool.as_ref())
            .await
            .unwrap();
    let stored_pairs: std::collections::HashSet<_> = stored
        .iter()
        .map(|json| {
            let avatar: BotAvatarSpec = serde_json::from_str(json).unwrap();
            (avatar.shape, avatar.color)
        })
        .collect();
    assert_eq!(stored.len(), 32);
    assert_eq!(stored_pairs, pairs);

    // A stale manager must neither recolor an existing bot nor accept a duplicate create.
    let stale = AgentManager::with_pool(pool.clone(), dir.path().join("agents"));
    let old: String = sqlx::query_scalar("SELECT avatar_json FROM bots WHERE slug = 'peer-0'")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let mut duplicate = persist_input("peer-0", "Duplicate");
    duplicate.create = true;
    assert!(matches!(
        persist_teammate_async(&stale, duplicate).await,
        Err(rushdino_common::AppError::Conflict(_))
    ));
    stale.hydrate().await.unwrap();
    let updated = persist_teammate_async(&stale, persist_input("peer-0", "Updated"))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_string(&updated.avatar.unwrap()).unwrap(),
        old
    );
}
