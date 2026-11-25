use super::*;

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rushdino-team-ops-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp agents dir");
    dir
}

fn persist_input(name: &str, description: &str) -> PersistTeammateInput {
    PersistTeammateInput {
        name: name.to_owned(),
        description: description.to_owned(),
        system_prompt: format!("You are {name}."),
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
    other_field.system_prompt = String::new();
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
        refusal.contains("never changes") && refusal.contains("rushdino agent create"),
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
async fn assignments_persist_selected_tier_and_reject_invalid_tiers() {
    let dir = tempfile::tempdir().unwrap();
    let manager = AgentManager::new(dir.path().to_owned());
    persist_teammate(&manager, persist_input("scout", "Finds sources")).unwrap();
    let pool = std::sync::Arc::new(sqlx::SqlitePool::connect(":memory:").await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let messages = AgentMessageStore::new(pool.clone());
    let conversations = ConversationManager::new(pool);
    for (requested, expected) in [
        (None, "fast"),
        (Some("balanced"), "balanced"),
        (Some("deep"), "deep"),
    ] {
        let record = assign_work(
            &manager,
            &messages,
            &conversations,
            AssignWorkInput {
                agent_id: "scout".into(),
                message: "task".into(),
                model_tier: requested.map(str::to_owned),
            },
            "test-profile",
            "test-model",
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
            Some(expected)
        );
    }
    let before = messages.list_all(100).await.unwrap().len();
    assert!(assign_work(
        &manager,
        &messages,
        &conversations,
        AssignWorkInput {
            agent_id: "scout".into(),
            message: "task".into(),
            model_tier: Some("unknown".into()),
        },
        "test-profile",
        "test-model",
    )
    .await
    .is_err());
    assert_eq!(messages.list_all(100).await.unwrap().len(), before);
}

#[test]
fn bot_contract_defaults_to_review_and_persists_through_updates() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let created = persist_teammate(&manager, persist_input("reviewer", "Reviews diffs")).unwrap();
    assert_eq!(created.oversight, Some(OversightLevel::Review));

    let mut invalid = persist_input("reviewer", "Reviews diffs");
    invalid.oversight = Some("unsupervised".to_owned());
    assert!(persist_teammate(&manager, invalid).is_err());

    let mut with_contract = persist_input("reviewer", "Reviews diffs");
    with_contract.owns = Some("PR diff audits with concrete defect reports".to_owned());
    with_contract.anti_jobs = Some("Never merge or push branches".to_owned());
    with_contract.oversight = Some("approve".to_owned());
    with_contract.proof_requirements =
        Some("File paths, line numbers, and failing checks".to_owned());
    let saved = persist_teammate(&manager, with_contract).unwrap();
    assert_eq!(saved.oversight, Some(OversightLevel::Approve));
    assert_eq!(
        saved.owns.as_deref(),
        Some("PR diff audits with concrete defect reports")
    );
    assert_eq!(
        saved.anti_jobs.as_deref(),
        Some("Never merge or push branches")
    );
    assert_eq!(
        saved.proof_requirements.as_deref(),
        Some("File paths, line numbers, and failing checks")
    );

    // An unrelated update preserves contract fields when omitted.
    let kept = persist_teammate(&manager, persist_input("reviewer", "Reviews code diffs")).unwrap();
    assert_eq!(kept.oversight, Some(OversightLevel::Approve));
    assert_eq!(kept.owns, saved.owns);
    assert_eq!(kept.anti_jobs, saved.anti_jobs);
    assert_eq!(kept.proof_requirements, saved.proof_requirements);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newly_created_bots_default_to_gpt_6_2_sol_unless_tier_or_model_given() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let plain = persist_teammate(&manager, persist_input("plain-bot", "Default model bot")).unwrap();
    assert_eq!(plain.model.as_deref(), Some("gpt-6.2-sol"));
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
