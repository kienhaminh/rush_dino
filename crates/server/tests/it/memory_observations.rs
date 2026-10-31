//! `memory_write` writes no memory, and memory_search reads the Observations dreams append
//! (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - `memory_write` without `file:` writes MEMORY.md, a daily note or an Observation instead of
//!   refusing;
//! - `file:` still reaches MEMORY.md or USER.md, or a team agent can still write SOUL.md;
//! - onboarding can no longer write IDENTITY.md;
//! - an appended Observation loses its provenance or evidence, is appended twice for one
//!   source, can be edited or deleted, is not marked unconsolidated by `memory_search`, or
//!   leaks from a Project into a global search;
//! - the agent template still asks agents to record or curate memory.
//!
//! The Dreamer does not exist yet, so the test appends Observations through the store as a
//! dream would.
//!
//! Writes `$CARGO_TARGET_TMPDIR/memory_observations.json`.

use crate::support::text_of;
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
const AGENT: &str = "researcher";

fn call(tool: &str, args: Value) -> String {
    format!("call {tool} {args}")
}

/// The output of the last `tool` message the mock has seen.
fn last_tool_result(mock: &Mock) -> String {
    mock.requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|request| {
            request["messages"]
                .as_array()?
                .iter()
                .rev()
                .find(|message| message["role"] == "tool")
                .map(text_of)
        })
        .unwrap_or_default()
}

/// A desktop turn submitted for `project`, which Main runs in that Project's scope.
async fn project_turn(api: &Signed, project: &str, message: &str) {
    let ack = api
        .turn_with("desktop", message, json!({"project_id": project}))
        .await;
    let run = ack["run_id"].as_str().expect("Project run id");
    let done = api
        .get(&format!(
            "/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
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
async fn memory_write_writes_no_memory_and_search_reads_observations() {
    let home = tempfile::tempdir().expect("home");
    let mock = Mock::new("Done.".to_owned());
    let (api, pool) = setup(home.path(), mock.clone()).await;
    let home = home.path();
    std::fs::write(home.join("MEMORY.md"), ORIGINAL_MEMORY).unwrap();
    std::fs::write(home.join("USER.md"), ORIGINAL_USER).unwrap();
    std::fs::write(home.join("SOUL.md"), ORIGINAL_SOUL).unwrap();
    std::fs::write(
        home.join("agents").join(format!("{AGENT}.md")),
        format!("---\nname: {AGENT}\ndescription: probe agent\ntools: memory_write\n---\n\nYou research.\n"),
    )
    .unwrap();
    let mut steps = Vec::new();

    // Onboarding still writes IDENTITY.md through `file:`.
    api.turn(
        "desktop",
        &call(
            "memory_write",
            json!({"file": "IDENTITY.md", "content": "Name: Probe"}),
        ),
    )
    .await;
    let identity = std::fs::read_to_string(home.join("IDENTITY.md")).unwrap();
    assert_eq!(identity, "Name: Probe");
    steps.push(json!({"step": "identity", "result": last_tool_result(&mock)}));

    api.turn(
        "desktop",
        &call(
            "memory_write",
            json!({"content": "NOTE_MARKER the user prefers squash merges"}),
        ),
    )
    .await;
    let note = last_tool_result(&mock);
    assert!(note.contains("does not record memory"), "{note}");
    steps.push(json!({"step": "refuse note", "result": note}));

    for (file, original) in [("MEMORY.md", ORIGINAL_MEMORY), ("USER.md", ORIGINAL_USER)] {
        api.turn(
            "desktop",
            &call(
                "memory_write",
                json!({"file": file, "content": "OVERWRITE_MARKER"}),
            ),
        )
        .await;
        let refused = last_tool_result(&mock);
        assert!(refused.contains("SOUL.md or IDENTITY.md"), "{refused}");
        assert_eq!(std::fs::read_to_string(home.join(file)).unwrap(), original);
        steps.push(json!({"step": format!("refuse {file}"), "result": refused}));
    }

    // A team agent cannot use `file:`.
    api.turn(
        "desktop",
        &call(
            "delegate",
            json!({"agent_name": AGENT, "task": call(
                "memory_write",
                json!({"file": "SOUL.md", "content": "HIJACK_MARKER"}),
            )}),
        ),
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(home.join("SOUL.md")).unwrap(),
        ORIGINAL_SOUL
    );
    let team_results: Vec<String> = mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|request| {
            let messages = request["messages"].as_array()?;
            messages
                .iter()
                .find(|message| message["role"] == "tool")
                .filter(|_| messages[0].to_string().contains("You research."))
                .map(text_of)
        })
        .collect();
    assert!(
        team_results
            .iter()
            .any(|result| result.contains("does not record memory")),
        "{team_results:?}"
    );

    assert_eq!(
        std::fs::read_to_string(home.join("MEMORY.md")).unwrap(),
        ORIGINAL_MEMORY
    );
    assert!(
        !home.join("memory").join("daily").exists()
            || std::fs::read_dir(home.join("memory").join("daily"))
                .unwrap()
                .next()
                .is_none()
    );
    assert_eq!(
        observation_count(&pool).await,
        0,
        "a tool appended an Observation"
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

    api.turn(
        "desktop",
        &call("memory_search", json!({"query": "GLOBAL_MARKER tabs"})),
    )
    .await;
    let global_search: Value = serde_json::from_str(&last_tool_result(&mock)).expect("search JSON");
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
    api.turn(
        "desktop",
        &call("memory_search", json!({"query": "PROJECT_MARKER"})),
    )
    .await;
    let leaked: Value = serde_json::from_str(&last_tool_result(&mock)).unwrap();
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
    project_turn(
        &api,
        &project_id,
        &call("memory_search", json!({"query": "PROJECT_MARKER"})),
    )
    .await;
    let project_search: Value = serde_json::from_str(&last_tool_result(&mock)).unwrap();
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
        &json!({"steps": steps, "teamResults": team_results, "globalSearch": global_search,
            "projectSearch": project_search, "observations": stored.len()}),
    );
}
