//! `memory_write` appends Observations instead of rewriting memory files (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - `memory_write` without `file:` overwrites MEMORY.md or writes a daily note instead of
//!   appending one `agent` Observation scoped to the conversation's Project or global;
//! - `file:` still reaches MEMORY.md or USER.md, or a team agent can still write SOUL.md;
//! - a blank note is stored as an empty Observation;
//! - onboarding can no longer write IDENTITY.md;
//! - a new Observation is not retrievable by `memory_search` in the same session, is not marked
//!   unconsolidated, or leaks from a Project into a global search;
//! - the agent template still asks agents to curate MEMORY.md.
//!
//! Writes `$CARGO_TARGET_TMPDIR/memory_observations.json`.
use crate::support::{
    mock_provider::{setup, Mock},
    server::write_artifact,
    signed::Signed,
};
use serde_json::{json, Value};

const ORIGINAL_MEMORY: &str = "# Memory\n\nORIGINAL_MEMORY_MARKER keep me.\n";
const ORIGINAL_USER: &str = "# User\n\nORIGINAL_USER_MARKER\n";
const ORIGINAL_SOUL: &str = "# Soul\n\nORIGINAL_SOUL_MARKER\n";
const AGENT: &str = "researcher";

fn call(tool: &str, args: Value) -> String {
    format!("call {tool} {args}")
}

fn text(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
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
                .map(text)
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

/// The notes `memory_write` appended; refused calls are failed-tool traces, not notes.
async fn observations(pool: &sqlx::SqlitePool) -> Vec<Value> {
    let rows: Vec<(Option<String>, String, String, String, String)> = sqlx::query_as(
        "SELECT project_id,provenance,kind,content,evidence_json FROM observations \
         WHERE kind='agent_note' ORDER BY sequence",
    )
    .fetch_all(pool)
    .await
    .expect("observations");
    rows.into_iter()
        .map(|(project, provenance, kind, content, evidence)| {
            json!({"projectId": project, "provenance": provenance, "kind": kind, "content": content,
                "evidence": serde_json::from_str::<Value>(&evidence).unwrap()})
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_write_appends_observations() {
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
            json!({"content": "OBS_MARKER the user prefers squash merges"}),
        ),
    )
    .await;
    let appended = last_tool_result(&mock);
    steps.push(json!({"step": "append", "result": appended}));
    assert!(appended.contains("Observation"), "{appended}");

    api.turn(
        "desktop",
        &call("memory_search", json!({"query": "OBS_MARKER squash"})),
    )
    .await;
    let search: Value = serde_json::from_str(&last_tool_result(&mock)).expect("search JSON");
    steps.push(json!({"step": "search", "result": search}));
    let hit = search["observations"]
        .as_array()
        .and_then(|hits| {
            hits.iter()
                .find(|hit| hit["content"].as_str().unwrap_or("").contains("OBS_MARKER"))
        })
        .cloned()
        .unwrap_or_else(|| panic!("the new Observation is not searchable: {search}"));
    assert_eq!(hit["unconsolidated"], true, "{hit}");
    assert_eq!(hit["provenance"], "agent", "{hit}");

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
        assert!(refused.contains("SOUL.md and IDENTITY.md"), "{refused}");
        assert_eq!(std::fs::read_to_string(home.join(file)).unwrap(), original);
        steps.push(json!({"step": format!("refuse {file}"), "result": refused}));
    }

    // A blank note is refused, not stored as an empty Observation.
    let notes_before = observations(&pool).await.len();
    api.turn(
        "desktop",
        &call("memory_write", json!({"content": " \n\t "})),
    )
    .await;
    let blank = last_tool_result(&mock);
    assert!(blank.contains("content is empty"), "{blank}");
    assert_eq!(observations(&pool).await.len(), notes_before);
    steps.push(json!({"step": "refuse blank", "result": blank}));

    // A team agent cannot use `file:`, but its notes append like Main's.
    for task in [
        call(
            "memory_write",
            json!({"file": "SOUL.md", "content": "HIJACK_MARKER"}),
        ),
        call(
            "memory_write",
            json!({"content": "TEAM_MARKER release cadence"}),
        ),
    ] {
        api.turn(
            "desktop",
            &call("delegate", json!({"agent_name": AGENT, "task": task})),
        )
        .await;
    }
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
                .map(text)
        })
        .collect();
    assert!(
        team_results
            .iter()
            .any(|result| result.contains("Only Main may write")),
        "{team_results:?}"
    );

    let project = api.post("/api/projects", json!({"name": "alpha"})).await;
    let project_id = project["id"].as_str().expect("project id").to_owned();
    project_turn(
        &api,
        &project_id,
        &call(
            "memory_write",
            json!({"content": "PROJECT_MARKER alpha ships weekly"}),
        ),
    )
    .await;
    api.turn(
        "desktop",
        &call("memory_search", json!({"query": "PROJECT_MARKER"})),
    )
    .await;
    let global_search: Value = serde_json::from_str(&last_tool_result(&mock)).unwrap();
    assert!(
        !global_search["observations"]
            .to_string()
            .contains("PROJECT_MARKER"),
        "{global_search}"
    );
    project_turn(
        &api,
        &project_id,
        &call("memory_search", json!({"query": "PROJECT_MARKER"})),
    )
    .await;
    let project_search: Value = serde_json::from_str(&last_tool_result(&mock)).unwrap();
    let project_hits = project_search["observations"].to_string();
    assert!(project_hits.contains("PROJECT_MARKER"), "{project_search}");
    assert!(!project_hits.contains("OBS_MARKER"), "{project_search}");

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
    let stored = observations(&pool).await;
    let summary: Vec<(Option<&str>, &str, &str)> = stored
        .iter()
        .map(|item| {
            (
                item["projectId"].as_str(),
                item["provenance"].as_str().unwrap(),
                item["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (None, "agent", "agent_note"),
            (None, "agent", "agent_note"),
            (Some(project_id.as_str()), "agent", "agent_note"),
        ],
        "{stored:?}"
    );
    assert_eq!(stored[0]["evidence"]["conversationId"], "desktop");
    assert!(stored[0]["evidence"]["runId"].is_string(), "{stored:?}");
    assert_eq!(stored[1]["evidence"]["agentId"], AGENT, "{stored:?}");

    let main_prompt = mock.requests.lock().unwrap()[0]["messages"][0].to_string();
    assert!(main_prompt.contains("Observation"), "{main_prompt}");
    for curation in ["Memory Maintenance", "update MEMORY.md", "curated"] {
        assert!(!main_prompt.contains(curation), "{curation}: {main_prompt}");
    }

    write_artifact(
        "memory_observations.json",
        &json!({"steps": steps, "teamResults": team_results, "observations": stored,
            "globalSearch": global_search, "projectSearch": project_search}),
    );
}
