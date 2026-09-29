use std::str::FromStr;
use std::sync::Arc;

use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;

use super::*;

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rushdino-team-ops-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp agents dir");
    dir
}

async fn message_and_conversation() -> (Arc<AgentMessageStore>, ConversationManager) {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true);
    let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    (
        Arc::new(AgentMessageStore::new(pool.clone())),
        ConversationManager::new(pool),
    )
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

#[test]
fn persist_then_list_returns_new_teammate_with_role() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    let role = "Cleans local CSV files and reports row counts";

    let saved = persist_teammate(&manager, persist_input("csv wrangler", role))
        .expect("persist should write the teammate");

    let listed = list_teammates(&manager);
    let found = listed
        .iter()
        .find(|teammate| teammate.name == saved.name)
        .expect("list should include the persisted teammate");

    assert_eq!(found.name, "csv-wrangler");
    assert_eq!(found.description, role);
    assert!(teammate_is_data_capable(found));
    assert_eq!(found.tools.as_deref(), Some(DEFAULT_DATA_TOOLS));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn assign_work_records_chosen_agent_identity() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    persist_teammate(
        &manager,
        persist_input("data-analyst", "Local data specialist"),
    )
    .expect("persist teammate");
    let (messages, conversations) = message_and_conversation().await;

    let assignment = assign_work(
        &manager,
        &messages,
        &conversations,
        AssignWorkInput {
            agent_id: "data-analyst".to_owned(),
            message: "Count rows in ./sales.csv".to_owned(),
        },
    )
    .await
    .expect("assign should persist");

    assert_eq!(assignment.agent_id, "data-analyst");
    assert_eq!(assignment.agent_name, "data-analyst");
    assert_eq!(assignment.to, "data-analyst");
    assert_eq!(assignment.from, OPERATOR_ID);
    assert_eq!(assignment.message, "Count rows in ./sales.csv");

    let inbox = messages.inbox("data-analyst", false).await.expect("inbox");
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].id, assignment.assignment_id);
    assert_eq!(inbox[0].from_agent, OPERATOR_ID);
    assert_eq!(inbox[0].to_agent, "data-analyst");

    let stored = conversations
        .get_messages(&assignment.conversation_id)
        .await
        .expect("conversation messages");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].content, "Count rows in ./sales.csv");
    assert_eq!(stored[0].role, Role::User);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn handoff_persists_sender_and_receiver() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    persist_teammate(&manager, persist_input("researcher", "Finds sources"))
        .expect("persist sender");
    persist_teammate(&manager, persist_input("writer", "Turns notes into prose"))
        .expect("persist receiver");
    let (messages, _) = message_and_conversation().await;

    let record = handoff(
        &manager,
        &messages,
        HandoffInput {
            from: "researcher".to_owned(),
            to: "writer".to_owned(),
            message: "Draft the findings from notes.md".to_owned(),
        },
    )
    .await
    .expect("handoff should persist");

    assert_eq!(record.from_agent, "researcher");
    assert_eq!(record.to_agent, "writer");
    assert_eq!(record.content, "Draft the findings from notes.md");

    let inbox = messages.inbox("writer", false).await.expect("inbox");
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].id, record.id);
    assert_eq!(inbox[0].from_agent, "researcher");
    assert_eq!(inbox[0].to_agent, "writer");

    let _ = std::fs::remove_dir_all(&dir);
}

// Ways a temperament can go wrong, written before the tests:
// - a teammate created without a chosen one has none, or gets a different one each time;
// - an update of another field drops it, or a later update quietly replaces it;
// - a multi-line value writes extra keys into the front-matter;
// - a teammate saved before temperaments existed is given one by an unrelated update, or can never be given one;
// - the value does not survive a save and reload.

#[test]
fn a_created_teammate_always_has_a_stable_temperament() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let saved = persist_teammate(&manager, persist_input("csv wrangler", "Cleans CSVs")).unwrap();
    let assigned = saved
        .temperament
        .clone()
        .expect("a created teammate is given a temperament");
    assert!(DEFAULT_TEMPERAMENTS.contains(&assigned.as_str()));
    assert_eq!(assigned, default_temperament("csv-wrangler"));
    assert_eq!(
        manager.get("csv-wrangler").unwrap().temperament,
        Some(assigned.clone())
    );
    let file = std::fs::read_to_string(dir.join("csv-wrangler.md")).unwrap();
    assert!(
        file.contains(&format!("temperament: {assigned}\n")),
        "{file}"
    );

    let mut chosen = persist_input("night owl", "Runs overnight batches");
    chosen.temperament = Some("  điềm tĩnh, mơ màng ".to_owned());
    assert_eq!(
        persist_teammate(&manager, chosen)
            .unwrap()
            .temperament
            .as_deref(),
        Some("điềm tĩnh, mơ màng")
    );

    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];
    let picks: std::collections::BTreeSet<_> =
        names.iter().map(|n| default_temperament(n)).collect();
    assert!(
        picks.len() >= 5,
        "defaults spread across the traits: {picks:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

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
        refusal.contains("never changes") && refusal.contains("spawn_agents"),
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

#[test]
fn a_teammate_saved_before_temperaments_existed_is_left_alone() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    std::fs::write(
        dir.join("old-rex.md"),
        "---\nname: old-rex\ndescription: Existing profile\n---\n\nKeep working.",
    )
    .unwrap();
    assert_eq!(manager.get("old-rex").unwrap().temperament, None);

    let mut update = persist_input("old-rex", "Existing profile, edited");
    update.system_prompt = String::new();
    let saved = persist_teammate(&manager, update).unwrap();
    assert_eq!(
        saved.temperament, None,
        "an unrelated update does not assign a personality"
    );
    assert!(!std::fs::read_to_string(dir.join("old-rex.md"))
        .unwrap()
        .contains("temperament"));

    let _ = std::fs::remove_dir_all(&dir);
}

// Ways a model tier can go wrong: an unknown tier is stored; an update that names none drops it;
// a refused change still writes; a new agent gets a tier nobody chose, which would silently move it
// off the profile's default model.

#[test]
fn a_model_tier_is_stored_kept_and_validated() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());

    let unchosen = persist_teammate(&manager, persist_input("plain", "Does chores")).unwrap();
    assert_eq!(
        unchosen.model_tier, None,
        "a new agent inherits the profile's default model"
    );

    let mut deep = persist_input("thinker", "Reasons hard");
    deep.model_tier = Some(" Deep ".to_owned());
    assert_eq!(
        persist_teammate(&manager, deep)
            .unwrap()
            .model_tier
            .as_deref(),
        Some("deep")
    );
    let file = std::fs::read_to_string(dir.join("thinker.md")).unwrap();
    assert!(file.contains("model_tier: deep\n"), "{file}");

    let mut other_field = persist_input("thinker", "Reasons harder");
    other_field.system_prompt = String::new();
    assert_eq!(
        persist_teammate(&manager, other_field)
            .unwrap()
            .model_tier
            .as_deref(),
        Some("deep")
    );

    let mut lighter = persist_input("thinker", "Reasons harder");
    lighter.model_tier = Some("fast".to_owned());
    assert_eq!(
        persist_teammate(&manager, lighter)
            .unwrap()
            .model_tier
            .as_deref(),
        Some("fast")
    );

    for bad in ["", "medium", "fast, deep", "fast\nmodel: gpt-4.1"] {
        let mut input = persist_input("thinker", "Reasons much harder");
        input.model_tier = Some(bad.to_owned());
        assert!(persist_teammate(&manager, input).is_err(), "{bad:?}");
    }
    let after = manager.get("thinker").unwrap();
    assert_eq!(
        (after.model_tier.as_deref(), after.description.as_str()),
        (Some("fast"), "Reasons harder")
    );
    assert_eq!(after.model, None, "a tier never writes a pinned model");

    let _ = std::fs::remove_dir_all(&dir);
}
