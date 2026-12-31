//! Desktop file chats queue work on the owner. The only server folder their shell writes is for checks.
use crate::support::{eventually, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

// Match the result to its bash call. Main also receives a message_bot receipt.
fn bash_result(h: &ToolHarness, scout: bool) -> Option<String> {
    let requests = h.requests.lock().unwrap();
    for request in requests.iter() {
        let messages = request["messages"].as_array().expect("request messages");
        let Some(system) = messages.first().and_then(|m| m["content"].as_str()) else {
            continue;
        };
        if system.contains("You are Scout") != scout {
            continue;
        }
        for pair in messages.windows(2) {
            let call = &pair[0]["tool_calls"][0];
            let result = &pair[1];
            if pair[0]["role"] == "assistant"
                && call["id"].is_string()
                && call["function"]["name"] == "bash"
                && result["role"] == "tool"
                && result["tool_call_id"] == call["id"]
            {
                return Some(result["content"].as_str().expect("bash output").to_owned());
            }
        }
    }
    None
}

fn step(tool: &str, args: Value) -> Value {
    json!([{"tool": tool, "args": args}])
}

#[tokio::test]
async fn a_bot_queues_a_write_without_a_server_folder() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let id = crate::personal_space::local_space(&h.api, &[("brief.txt", "text")]).await;
    let route = format!("/api/spaces/{id}");
    let task = json!({"steps": [
        step("space", json!({"action":"write_file", "path":"offline.md","content":"queued"})),
    ]});
    let sent = h
        .api
        .post(
            &format!("{route}/files/messages"),
            json!({"path":"brief.txt","message":task.to_string()}),
        )
        .await;
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    assert!(chat["round"].is_null(), "{chat}");
    let job: String = sqlx::query_scalar(
        "SELECT state FROM space_local_jobs WHERE space_id=? AND path='offline.md'",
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
async fn file_turns_check_their_work_without_writing_a_server_folder() {
    // Probe the host before either bot runs, independently of the tool results.
    #[cfg(target_os = "linux")]
    let guarded = rushdino_security::landlock_guard::available();
    #[cfg(target_os = "macos")]
    let guarded = std::path::Path::new(rushdino_security::confinement::SANDBOX_EXEC).is_file();
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let guarded = false;

    // Outside the temp folders, which every check may write.
    let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api
        .post(
            "/api/bots",
            json!({
                "name": "scout",
                "description": "Runs shell commands",
                "systemPrompt": "You are Scout, a teammate.",
                "inboxEnabled": true,
                "create": true,
            }),
        )
        .await;
    let space_id = crate::personal_space::local_space(&h.api, &[("notes.md", "doc")]).await;
    let path = "notes.md";
    let shell = |name: &str| {
        let outside = base.path().join(name).display().to_string();
        let command = format!("echo $((6*7)) > sum && cat sum && printf x > '{outside}'");
        step("bash", json!({ "command": command }))
    };
    let scout_task = json!({"steps":[shell("scout.txt")]}).to_string();
    let main_task = json!({"steps":[shell("main.txt"),step("message_bot",json!({"to":"scout","content":scout_task}))]});
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files/messages"),
            Some(json!({"path": path, "message": main_task.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let chat = h
        .api
        .wait_group(sent["file"]["groupId"].as_str().unwrap())
        .await;
    assert!(chat["round"].is_null(), "{chat}");
    for (bot, scout) in [("main", false), ("scout", true)] {
        let result = eventually(|| async { bash_result(&h, scout) }, Option::is_some)
            .await
            .unwrap_or_else(|| panic!("{bot}: missing bash result"));
        assert!(
            !base.path().join(format!("{bot}.txt")).exists(),
            "{bot}: wrote outside"
        );
        if guarded {
            assert!(
                result.contains("stdout:\n42\n")
                    && result.contains("Checks write only in their own"),
                "{bot}: {result}"
            );
        } else {
            assert_eq!(
                result,
                "[tool_error:bash] agent error: This host cannot enforce the Space write fence. Use a connected file tool for this format.",
                "{bot}: bash must refuse before running"
            );
        }
    }
    let mission = sent["file"]["missionId"].as_str().unwrap();
    let pool = h.state.pool();
    assert!(!sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM space_bindings WHERE mission_id=?)"
    )
    .bind(mission)
    .fetch_one(pool.as_ref())
    .await
    .unwrap());
    // An existing legacy pin cannot be repurposed as a new local chat.
    sqlx::query("INSERT INTO space_bindings(mission_id,folder) VALUES (?,?)")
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
