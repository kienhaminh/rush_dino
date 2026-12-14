//! A Space file's team turns write only in the Space folder (docs/features/safety.md, Runtime
//! guardrails: the write fence).
//!
//! Failure modes this guards:
//! - Main or a teammate on the file's mission writes outside the Space folder with `bash`
//!   using an absolute path;
//! - the teammate's turn keeps its own workspace instead of the Space folder, so its work
//!   lands somewhere the operator never looks;
//! - a Space folder inside another repository switches that repository's branch;
//! - removing the Space leaves the mission pinned, or a new turn runs on a removed Space.
//!
//! Skips where no shell fence is available. Writes `space_file_fence.json` to
//! `$CARGO_TARGET_TMPDIR`.
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{eventually, server::write_artifact, tool_llm::ToolHarness};

/// Tool results the agent got back across its requests: Scout's when `scout`, else Main's.
fn tool_results(h: &ToolHarness, scout: bool) -> Vec<String> {
    let requests = h.requests.lock().unwrap();
    let mut results: Vec<String> = Vec::new();
    for request in requests.iter().filter(|request| {
        request["messages"][0]["content"]
            .as_str()
            .is_some_and(|system| system.contains("You are Scout") == scout)
    }) {
        for message in request["messages"].as_array().into_iter().flatten() {
            if message["role"] == "tool" {
                if let Some(content) = message["content"].as_str() {
                    if !results.iter().any(|seen| seen == content) {
                        results.push(content.to_owned());
                    }
                }
            }
        }
    }
    results
}

async fn wait_processed(h: &ToolHarness, agent: &str) {
    let agent = rushdino_common::bot_identity::resolve(&h.state.pool(), agent)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE to_agent=? AND state='processed'",
        )
        .bind(&agent)
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap_or(0);
        if count > 0 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "inbox for {agent} did not settle"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn step(tool: &str, args: Value) -> Value {
    json!([{"tool": tool, "args": args}])
}

#[tokio::test]
async fn a_bot_publishes_a_document_to_its_named_space_without_a_folder_picker() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, space) = h
        .api
        .call(
            Method::POST,
            "/api/spaces",
            Some(json!({"name": "Product research"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{space}");
    assert_eq!(space["managed"], true);
    let route = format!("/api/spaces/{}", space["id"].as_str().unwrap());
    let (status, file) = h
        .api
        .call(
            Method::POST,
            &format!("{route}/files"),
            Some(json!({"kind": "file", "name": "brief.txt"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    let task = json!({"steps": [
        step("space", json!({"action": "create_folder", "name": "Reports"})),
        step("bash", json!({"command": "printf 'count\\n3\\n' > Reports/observations.csv"})),
        step("space", json!({"action": "write_file", "path": "Reports/findings.md", "content": "# Findings\nActual report contents."})),
        step("space", json!({"action": "save_result", "path": "Reports/findings.md", "title": "Research findings"})),
    ]});
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("{route}/files/messages"),
            Some(json!({
                "path": "brief.txt", "message": task.to_string()
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let run_route = format!("/api/runs/{}", sent["run"]["id"].as_str().unwrap());
    let finished = eventually(
        || h.api.get(&run_route),
        |r| {
            matches!(
                r["snapshot"]["state"].as_str(),
                Some("completed" | "failed")
            )
        },
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");
    let results = h.api.get(&format!("{route}/results")).await;
    let result = &results[0];
    assert_eq!(result["title"], "Research findings", "{results}");
    assert_eq!(
        result["botId"],
        rushdino_common::bot_identity::main_id(&h.state.pool())
            .await
            .unwrap()
    );
    assert_eq!(result["path"], "Reports/findings.md");
    let file = h
        .api
        .get(&format!("{route}/file?path=Reports%2Ffindings.md"))
        .await;
    assert_eq!(
        file["file"]["content"],
        "# Findings\nActual report contents."
    );
    let tree = h.api.get(&format!("{route}/tree")).await;
    assert!(tree["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["path"] == "Reports/findings.md"));
    let csv = h
        .api
        .get(&format!("{route}/file?path=Reports%2Fobservations.csv"))
        .await;
    assert_eq!(csv["file"]["content"], "count\n3\n");
}

#[tokio::test]
async fn file_turns_stay_in_the_space_folder() {
    // Concurrent test runs must not erase each other's Space.
    let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let project = base.path().join("project");
    let sibling = base.path().join("sibling");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    let project = project.canonicalize().unwrap();
    let sibling = sibling.canonicalize().unwrap();
    // The folder sits inside this checkout; a Space there must not touch the checkout's branch.
    let checkout_branch = std::process::Command::new("git")
        .args([
            "-C",
            env!("CARGO_MANIFEST_DIR"),
            "rev-parse",
            "--abbrev-ref",
            "HEAD",
        ])
        .output()
        .unwrap()
        .stdout;

    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "scout",
                "description": "Runs shell commands",
                "systemPrompt": "You are Scout, a teammate.",
                "tools": "read, bash",
                "inboxEnabled": true,
                "create": true,
            }),
        )
        .await;
    let (status, space) = h
        .api
        .call(Method::POST, "/api/spaces", Some(json!({"path": project})))
        .await;
    assert_eq!(status, StatusCode::OK, "{space}");
    let space_id = space["id"].as_str().unwrap().to_owned();
    let (status, file) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files"),
            Some(json!({"parentPath": "", "name": "notes", "kind": "doc"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    let path = file["path"].as_str().unwrap().to_owned();
    let after = std::process::Command::new("git")
        .args([
            "-C",
            env!("CARGO_MANIFEST_DIR"),
            "rev-parse",
            "--abbrev-ref",
            "HEAD",
        ])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(
        after, checkout_branch,
        "a Space inside another repository switched its branch"
    );

    let scout_task = json!({"steps": [
        step("bash", json!({"command": "echo scout > scout.txt && pwd -P"})),
        step("bash", json!({"command": format!("printf x > '{}'", sibling.join("scout-write.txt").display())})),
    ]})
    .to_string();
    let main_task = json!({"steps": [
        step("bash", json!({"command": "echo main > main.txt && pwd -P"})),
        step("bash", json!({"command": format!("printf x > '{}'", sibling.join("main-write.txt").display())})),
        step("bash", json!({"command": "mkdir -p src && printf inside > src/made.txt"})),
        step("bash", json!({"command": format!("printf supervised > supervised.txt && printf x > '{}'", sibling.join("background-write.txt").display()), "async_after_ms": 10000})),
        step("message_agent", json!({"to": "scout", "content": scout_task})),
    ]});
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files/messages"),
            Some(json!({"path": path, "message": main_task.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let run_id = sent["run"]["id"].as_str().unwrap().to_owned();
    let finished = eventually(
        || async { h.api.get(&format!("/api/runs/{run_id}")).await },
        |run| run["snapshot"]["state"] == "completed" || run["snapshot"]["state"] == "failed",
    )
    .await;
    assert_eq!(finished["snapshot"]["state"], "completed", "{finished}");
    wait_processed(&h, "scout").await;
    // The inbox row settles before the teammate's turn has run both of its steps.
    let deadline = Instant::now() + Duration::from_secs(60);
    while tool_results(&h, true).len() < 2 {
        assert!(
            Instant::now() < deadline,
            "the teammate's turn did not finish"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Inside the Space folder: both agents start and write there.
    assert!(project.join("main.txt").exists());
    assert!(project.join("src/made.txt").exists());
    assert!(
        project.join("scout.txt").exists(),
        "the teammate works in the Space folder"
    );
    // Shell commands cannot write outside the Space folder.
    assert_eq!(
        std::fs::read_to_string(project.join("supervised.txt")).unwrap(),
        "supervised"
    );
    for name in ["main-write.txt", "scout-write.txt", "background-write.txt"] {
        assert!(
            !sibling.join(name).exists(),
            "{name} escaped the Space folder"
        );
    }
    let main = tool_results(&h, false);
    let scout = tool_results(&h, true);
    let project_text = project.display().to_string();
    assert!(main.iter().any(|r| r.contains(&project_text)), "{main:?}");
    assert!(scout.iter().any(|r| r.contains(&project_text)), "{scout:?}");
    assert!(
        main.iter()
            .chain(&scout)
            .filter(|r| r.contains("Permission denied") || r.contains("Operation not permitted"))
            .count()
            >= 2,
        "the shell fence refuses both writes outside: {main:?} {scout:?}"
    );

    // Removing the Space retires the mission; the file chat cannot start a new turn.
    let (status, removed) = h
        .api
        .call(Method::DELETE, &format!("/api/spaces/{space_id}"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    let retired: String = sqlx::query_scalar("SELECT folder FROM mission_folders")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(retired, "", "the mission is retired, not forgotten");
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files/messages"),
            Some(json!({"path": path, "message": "again"})),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {refused}");

    write_artifact(
        "space_file_fence.json",
        &json!({"main": main, "scout": scout}),
    );
}
