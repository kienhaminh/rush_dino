//! Bot cursors in a Space file come from the tool calls the bots really made there
//! (docs/features/spaces.md, Cursors).
//!
//! Failure modes this guards:
//! - a teammate's turn logs its calls in a registry the cursors route never reads;
//! - a frame written by absolute path is not placed on the canvas;
//! - a bot that finished vanishes at once instead of lingering so its cursor can fade.
use std::{
    path::Path,
    time::{Duration, Instant},
};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::tool_llm::ToolHarness;

fn step(tool: &str, args: Value) -> Value {
    json!([{"tool": tool, "args": args}])
}

#[tokio::test]
async fn cursors_follow_main_and_a_teammate_on_a_canvas() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("space_cursors");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let project = base.canonicalize().unwrap();

    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "pixel",
                "description": "Draws frames",
                "systemPrompt": "You are Pixel, a teammate.",
                "tools": "read, edit",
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
    let (status, canvas) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files"),
            Some(json!({"parentPath": "", "name": "App", "kind": "canvas"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{canvas}");
    let canvas = canvas["path"].as_str().unwrap().to_owned();
    let frame = format!("{canvas}/Home.svg");
    let cursors_route = format!("/api/spaces/{space_id}/cursors?path={canvas}");
    let before = h.api.get(&cursors_route).await;
    assert_eq!(before, json!([]), "a canvas nobody opened has no cursors");

    // The teammate reads by absolute path (which also keeps the task preview in its prompt free
    // of JSON the recorded LLM would misread).
    let pixel_task = json!({"steps": [
        step("read", json!({"path": project.join(&frame)})),
        step("edit", json!({"path": frame, "oldText": "Hi", "newText": "Hello"})),
    ]})
    .to_string();
    let main_task = json!({"steps": [
        step("write", json!({
            "path": project.join(&frame),
            "content": "<svg width=\"100\" height=\"100\"><text>Hi</text></svg>",
        })),
        step("message_agent", json!({"to": "pixel", "content": pixel_task})),
    ]});
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files/messages"),
            Some(json!({"path": canvas, "message": main_task.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");

    // Both bots' calls show up: Main rests on the frame it wrote, Pixel on the one it edited.
    let edited = |list: &Value, bot: &str| {
        list.as_array().into_iter().flatten().any(|c| {
            c["botId"] == bot && c["at"]["action"] == "edit" && c["at"]["running"] == false
        })
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let cursors = loop {
        let list = h.api.get(&cursors_route).await;
        if edited(&list, "main") && edited(&list, "pixel") {
            break list;
        }
        assert!(
            Instant::now() < deadline,
            "the bots' calls never showed: {list}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let list = cursors.as_array().unwrap();
    let main = list.iter().find(|c| c["botId"] == "main").unwrap();
    assert_eq!(main["at"]["path"], frame, "{cursors}");
    assert_eq!(main["doing"]["action"], "message", "{cursors}");
    assert_eq!(main["doing"]["to"], "pixel", "{cursors}");
    let pixel = list.iter().find(|c| c["botId"] == "pixel").unwrap();
    assert_eq!(pixel["at"]["path"], frame, "{cursors}");
    assert_eq!(pixel["at"]["tool"], "edit", "{cursors}");
    assert!(
        std::fs::read_to_string(project.join(&frame))
            .unwrap()
            .contains("Hello"),
        "the teammate's edit landed"
    );
    // Contents never leave the log.
    assert!(!cursors.to_string().contains("<svg"), "{cursors}");
}
