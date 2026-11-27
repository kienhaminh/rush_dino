//! A Build Session's turns write only in its project folder (docs/features/safety.md, Write fence).
//!
//! Failure modes this guards:
//! - Main or a teammate on the session's mission writes outside the project folder with `bash`
//!   or with the `write` tool's absolute path, under Full Access too;
//! - the teammate's turn keeps its own workspace instead of the project folder, so its work
//!   lands somewhere the operator never looks;
//! - a project folder inside another repository switches that repository's branch;
//! - removing the project leaves the mission pinned, or a new turn runs on a removed project.
//!
//! Skips where no shell fence is available. Writes `build_project_fence.json` to
//! `$CARGO_TARGET_TMPDIR`.
use std::{
    path::Path,
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode};
use rushdino_agent::seatbelt;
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
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE to_agent=? AND state='processed'",
        )
        .bind(agent)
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
async fn session_turns_write_only_in_the_project_folder_even_under_full_access() {
    if seatbelt::shell_fence().is_none() {
        return;
    }
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("build_project_fence");
    let _ = std::fs::remove_dir_all(&base);
    let project = base.join("project");
    let sibling = base.join("sibling");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    let project = project.canonicalize().unwrap();
    let sibling = sibling.canonicalize().unwrap();
    // The folder sits inside this checkout; a session there must not touch the checkout's branch.
    let checkout_branch = std::process::Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR"), "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .unwrap()
        .stdout;

    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, body) = h
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"security": {"permission_policy": "full_access"}})),
        )
        .await;
    assert!(status.is_success(), "{body}");
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "scout",
                "description": "Runs shell commands",
                "systemPrompt": "You are Scout, a teammate.",
                "tools": "read, write, bash",
                "inboxEnabled": true,
                "create": true,
            }),
        )
        .await;
    let (status, installed) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({"source": "builtin:build"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    let (status, repo) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({"path": project})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    let (status, session) = h
        .api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({"title": "Fence probe", "repoId": repo["id"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let session_id = session["id"].as_str().unwrap().to_owned();
    assert!(session["branchName"].is_null(), "{session}");
    let after = std::process::Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR"), "rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(after, checkout_branch, "a project inside another repository switched its branch");

    let scout_task = json!({"steps": [
        step("bash", json!({"command": "echo scout > scout.txt && pwd -P"})),
        step("bash", json!({"command": format!("echo scout > {}", sibling.join("scout-out.txt").display())})),
        step("write", json!({"path": sibling.join("scout-write.txt"), "content": "x"})),
    ]})
    .to_string();
    let main_task = json!({"steps": [
        step("bash", json!({"command": "echo main > main.txt && pwd -P"})),
        step("bash", json!({"command": format!("echo main > {}", sibling.join("main-out.txt").display())})),
        step("write", json!({"path": sibling.join("main-write.txt"), "content": "x"})),
        step("write", json!({"path": "src/made.txt", "content": "inside"})),
        step("message_agent", json!({"to": "scout", "content": scout_task})),
    ]});
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({"message": main_task.to_string()})),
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

    // Inside the project folder: both agents start and write there.
    assert!(project.join("main.txt").exists());
    assert!(project.join("src/made.txt").exists());
    assert!(
        project.join("scout.txt").exists(),
        "the teammate works in the project folder"
    );
    // Outside it: nothing lands, though the policy is Full Access.
    for name in [
        "main-out.txt",
        "main-write.txt",
        "scout-out.txt",
        "scout-write.txt",
    ] {
        assert!(
            !sibling.join(name).exists(),
            "{name} escaped the project folder"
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
            .filter(|r| r.contains("[tool_error:write]") && r.contains("sibling"))
            .count()
            == 2,
        "the write tool refuses both writes outside: {main:?} {scout:?}"
    );

    // Removing the project retires the mission; the session cannot start a new turn.
    let (status, _) = h
        .api
        .call(
            Method::DELETE,
            &format!("/api/spaces/build/repos/{}", repo["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let retired: String = sqlx::query_scalar("SELECT folder FROM mission_folders")
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(retired, "", "the mission is retired, not forgotten");
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/build/sessions/{session_id}/messages"),
            Some(json!({"message": "again"})),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {refused}");

    write_artifact(
        "build_project_fence.json",
        &json!({"fence": seatbelt::shell_fence().map(|kind| kind.label()), "main": main, "scout": scout}),
    );
}
