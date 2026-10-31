//! A turn writes no memory, and `rushdino memory search` reads the Observations dreams append
//! (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - a turn writes MEMORY.md or an Observation;
//! - an appended Observation loses its provenance or evidence, is appended twice for one
//!   source, can be edited or deleted, is not marked unconsolidated by memory search, or
//!   leaks from a Project into a global search;
//! - the agent template still asks agents to record or curate memory.
//!
//! The Dreamer does not exist yet, so the test appends Observations through the store as a
//! dream would.
//!
//! Writes `$CARGO_TARGET_TMPDIR/memory_observations.json`.

use crate::support::{
    mock_provider::{setup, Mock},
    server::write_artifact,
    signed::Signed,
};
use rushdino_agent::observations::{
    Evidence, NewObservation, ObservationKind, ObservationStore, Provenance,
};
use serde_json::{json, Value};

const ORIGINAL_MEMORY: &str = "# Memory\n\nORIGINAL_MEMORY_MARKER keep me.\n";
const ORIGINAL_USER: &str = "# User\n\nORIGINAL_USER_MARKER\n";
const ORIGINAL_SOUL: &str = "# Soul\n\nORIGINAL_SOUL_MARKER\n";
/// `rushdino memory search` as the operator, inside `project` when given.
async fn memory_search(api: &Signed, args: Value, project: Option<&str>) -> Value {
    api.post(
        "/api/agent-tools/memory",
        json!({"args": args, "projectId": project}),
    )
    .await
}

async fn observation_count(pool: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM observations")
        .fetch_one(pool)
        .await
        .expect("observations")
}

/// What a dream extracts from the user correcting a reply in `conversation`.
fn correction(source: &str, project: Option<&str>, content: &str) -> NewObservation {
    NewObservation {
        source_id: source.to_owned(),
        project_id: project.map(str::to_owned),
        provenance: Provenance::User,
        kind: ObservationKind::Correction,
        signal: None,
        content: content.to_owned(),
        evidence: Evidence {
            conversation_id: Some("desktop".to_owned()),
            user_message_id: Some(format!("{source}-message")),
            third_party_quotes: vec!["spaces are fine, says Bob".to_owned()],
            ..Evidence::default()
        },
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_turn_writes_no_memory_and_search_reads_observations() {
    let home = tempfile::tempdir().expect("home");
    let mock = Mock::new("Done.".to_owned());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let home = home.path();
    std::fs::write(home.join("MEMORY.md"), ORIGINAL_MEMORY).unwrap();
    std::fs::write(home.join("USER.md"), ORIGINAL_USER).unwrap();
    std::fs::write(home.join("SOUL.md"), ORIGINAL_SOUL).unwrap();
    let steps: Vec<Value> = Vec::new();
    api.turn("desktop", "hello").await;
    assert_eq!(
        std::fs::read_to_string(home.join("MEMORY.md")).unwrap(),
        ORIGINAL_MEMORY
    );
    assert_eq!(
        observation_count(&pool).await,
        0,
        "a turn appended an Observation"
    );

    // What a dream appends: idempotent on its source and immutable.
    let project = api.post("/api/projects", json!({"name": "alpha"})).await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let store = ObservationStore::new(std::sync::Arc::new(pool.clone()));
    let global = store
        .append(correction("dream:global-1", None, "GLOBAL_MARKER use tabs"))
        .await
        .expect("append global");
    let again = store
        .append(correction("dream:global-1", None, "GLOBAL_MARKER use tabs"))
        .await
        .expect("append again");
    assert_eq!(again.id, global.id);
    store
        .append(correction(
            "dream:project-1",
            Some(&project_id),
            "PROJECT_MARKER alpha ships weekly",
        ))
        .await
        .expect("append project");
    assert_eq!(observation_count(&pool).await, 2);
    for statement in [
        "UPDATE observations SET content='edited'",
        "DELETE FROM observations",
    ] {
        assert!(
            sqlx::query(statement).execute(&pool).await.is_err(),
            "{statement}"
        );
    }

    let global_search = memory_search(&api, json!({"query": "GLOBAL_MARKER tabs"}), None).await;
    let hit = global_search["global"]["observations"]
        .as_array()
        .and_then(|hits| {
            hits.iter().find(|hit| {
                hit["content"]
                    .as_str()
                    .unwrap_or("")
                    .contains("GLOBAL_MARKER")
            })
        })
        .cloned()
        .unwrap_or_else(|| panic!("the Observation is not searchable: {global_search}"));
    assert_eq!(hit["unconsolidated"], true, "{hit}");
    assert_eq!(hit["provenance"], "user", "{hit}");
    let leaked = memory_search(&api, json!({"query": "PROJECT_MARKER"}), None).await;
    assert!(
        !leaked["global"].to_string().contains("PROJECT_MARKER"),
        "{leaked}"
    );
    assert!(leaked.get("project").is_none(), "{leaked}");
    // Outside any Project the Project's Observation is found, but only in its own labelled layer.
    assert!(
        leaked["projects"][0]["observations"]
            .to_string()
            .contains("PROJECT_MARKER"),
        "{leaked}"
    );
    assert_eq!(leaked["projects"][0]["projectId"], project_id.as_str());
    let project_search =
        memory_search(&api, json!({"query": "PROJECT_MARKER"}), Some(&project_id)).await;
    // The layers stay apart: the Project's Observation only in its layer, never in the global one.
    let project_hits = project_search["project"]["observations"].to_string();
    assert!(project_hits.contains("PROJECT_MARKER"), "{project_search}");
    assert!(!project_hits.contains("GLOBAL_MARKER"), "{project_search}");
    assert!(
        !project_search["global"]
            .to_string()
            .contains("PROJECT_MARKER"),
        "{project_search}"
    );
    assert_eq!(project_search["project"]["projectId"], project_id.as_str());
    assert!(project_search["precedence"].is_string(), "{project_search}");

    let stored = store
        .list_since(None, 0, 10)
        .await
        .expect("list global Observations");
    assert_eq!(stored.len(), 1, "{stored:?}");
    assert_eq!(
        stored[0].evidence.third_party_quotes,
        ["spaces are fine, says Bob"]
    );

    let main_prompt = mock.requests.lock().unwrap()[0]["messages"][0].to_string();
    assert!(main_prompt.contains("Dreaming"), "{main_prompt}");
    for curation in [
        "Memory Maintenance",
        "update MEMORY.md",
        "curated",
        "record it with `memory_write`",
    ] {
        assert!(!main_prompt.contains(curation), "{curation}: {main_prompt}");
    }

    write_artifact(
        "memory_observations.json",
        &json!({"steps": steps, "globalSearch": global_search,
            "projectSearch": project_search, "observations": stored.len()}),
    );
}
