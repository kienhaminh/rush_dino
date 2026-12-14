//! Desktop file chats queue work on the owner and never run in server folders.
use crate::support::{eventually, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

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

fn step(tool: &str, args: Value) -> Value {
    json!([{"tool": tool, "args": args}])
}

#[tokio::test]
async fn a_bot_publishes_a_catalogued_file_without_copying_bytes() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let id = crate::personal_space::local_space(
        &h.api,
        &[("brief.txt", "text"), ("findings.md", "doc")],
    )
    .await;
    let route = format!("/api/spaces/{id}");
    let task = json!({"steps": [
        step("space", json!({"action":"write_file", "path":"offline.md","content":"queued"})),
        step("space", json!({"action":"save_result","path":"findings.md","title":"Research findings"})),
    ]});
    let sent = h
        .api
        .post(
            &format!("{route}/files/messages"),
            json!({"path":"@local/brief.txt","message":task.to_string()}),
        )
        .await;
    let finished = h
        .api
        .wait_terminal(sent["run"]["id"].as_str().unwrap())
        .await;
    assert_eq!(finished["state"], "completed", "{finished}");
    let results = h.api.get(&format!("{route}/results")).await;
    let result = &results[0];
    assert_eq!(result["title"], "Research findings", "{results}");
    assert_eq!(
        result["botId"],
        rushdino_common::bot_identity::main_id(&h.state.pool())
            .await
            .unwrap()
    );
    assert_eq!(result["path"], "@local/findings.md");
    assert_eq!(result["manifest"], json!([]));
    let job: String = sqlx::query_scalar(
        "SELECT state FROM space_local_jobs WHERE space_id=? AND path='@local/offline.md'",
    )
    .bind(&id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(job, "waiting_for_device");
    assert!(!home.path().join("space-files").exists());
    h.stop().await;
}

#[tokio::test]
async fn file_turns_never_use_a_server_folder() {
    let base = tempfile::tempdir().unwrap();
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
    let space_id = crate::personal_space::local_space(&h.api, &[("notes.md", "doc")]).await;
    let path = "@local/notes.md";
    let shell = |name: &str| {
        step(
            "bash",
            json!({"command":format!("printf x > '{}'",base.path().join(name).display())}),
        )
    };
    let scout_task = json!({"steps":[shell("scout.txt")]}).to_string();
    let main_task = json!({"steps":[shell("main.txt"),step("message_agent",json!({"to":"scout","content":scout_task}))]});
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
    let scout = eventually(
        || async { tool_results(&h, true) },
        |results| !results.is_empty(),
    )
    .await;
    let main = tool_results(&h, false);
    for (bot, results) in [("scout", scout), ("main", main)] {
        assert!(
            results
                .iter()
                .any(|result| result.contains("disabled in a Space chat")),
            "{bot}: {results:?}"
        );
        assert!(!base.path().join(format!("{bot}.txt")).exists());
    }
    let mission = sent["file"]["missionId"].as_str().unwrap();
    let pool = h.state.pool();
    assert!(!sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM mission_folders WHERE mission_id=?)"
    )
    .bind(mission)
    .fetch_one(pool.as_ref())
    .await
    .unwrap());
    // An existing legacy pin cannot be repurposed as a new local chat.
    sqlx::query("INSERT INTO mission_folders(mission_id,folder) VALUES (?,?)")
        .bind(mission)
        .bind(base.path().to_str().unwrap())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files/messages"),
            Some(json!({"path":path,"message":"again"})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    h.stop().await;
}
