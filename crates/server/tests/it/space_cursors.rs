//! Bot cursors in a Space file come from the tool calls the bots really made there
//! (docs/features/spaces.md, Cursors).
//!
//! Failure modes this guards:
//! - a teammate's turn logs its calls in a registry the cursors route never reads;
//! - a frame queued through Space is not placed on the canvas;
//! - a bot that finished vanishes at once instead of lingering so its cursor can fade;
//! - a bot at work on a part has no place to rest until its first change lands.
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{text_of, tool_llm::ToolHarness};

const CANVAS: &str = "App.canvas";

#[tokio::test]
async fn cursors_follow_main_and_a_teammate_on_a_canvas() {
    let home = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "pixel",
                "description": "Draws frames",
                "systemPrompt": "You are Pixel, a teammate.",
                "tools": "read, space",
                "inboxEnabled": true,
                "create": true,
            }),
        )
        .await;
    let space_id = crate::personal_space::local_space(&h.api, &[(CANVAS, "canvas")]).await;
    let frame = format!("{CANVAS}/Home.svg");
    let peer_frame = format!("{CANVAS}/Peer.svg");
    let cursors_route = format!("/api/spaces/{space_id}/cursors?path={CANVAS}");
    let before = h.api.get(&cursors_route).await;
    assert_eq!(before, json!([]), "a canvas nobody opened has no cursors");

    // Both speak about the message, one after the other; each makes a frame, then takes a part.
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|request| {
        request["messages"]
            .to_string()
            .contains("open_parts")
            .then(|| r#"{"members":["main","pixel"]}"#.to_owned())
    }));
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|request| {
        let messages = request["messages"].as_array()?;
        let turn = messages.iter().rposition(|m| m["role"] == "user")?;
        let prompt = text_of(&messages[turn]);
        if !prompt.contains("it is your turn to speak") {
            return None;
        }
        let name = if prompt.contains("You are @main ") {
            "Home"
        } else {
            "Peer"
        };
        let steps = [
            json!({"tool":"space", "args":{"action":"create_file", "parent":CANVAS, "kind":"svg_frame", "name":name}}),
            json!({"tool":"group_chat", "args":{"action":"create_task", "title":name, "area":format!("{name} frame")}}),
        ];
        let taken = messages[turn..]
            .iter()
            .filter(|m| m["role"] == "assistant")
            .count();
        steps.get(taken).cloned()
    }));
    let at_work = h.llm.pause_request_containing("Do your part now");
    let (status, sent) = h
        .api
        .call(
            Method::POST,
            &format!("/api/spaces/{space_id}/files/messages"),
            Some(json!({"path": CANVAS, "message": "Draw the home frame and a second one"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");

    // Both bots' calls show up on the frames they queued.
    let edited = |list: &Value, bot: &str| {
        list.as_array().into_iter().flatten().any(|c| {
            c["botId"] == bot && c["at"]["action"] == "create" && c["at"]["running"] == false
        })
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let main_id = rushdino_common::bot_identity::main_id(&h.state.pool())
        .await
        .unwrap();
    let pixel_id = rushdino_common::bot_identity::resolve(&h.state.pool(), "pixel")
        .await
        .unwrap();
    let cursors = loop {
        let list = h.api.get(&cursors_route).await;
        if edited(&list, &main_id) && edited(&list, &pixel_id) {
            break list;
        }
        assert!(
            Instant::now() < deadline,
            "the bots' calls never showed: {list}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let list = cursors.as_array().unwrap();
    let main = list.iter().find(|c| c["botId"] == main_id).unwrap();
    assert_eq!(main["at"]["path"], frame, "{cursors}");
    assert_eq!(main["doing"]["action"], "plan", "{cursors}");
    assert_eq!(main["doing"]["tool"], "group_chat", "{cursors}");
    let pixel = list.iter().find(|c| c["botId"] == pixel_id).unwrap();
    assert_eq!(pixel["at"]["path"], peer_frame, "{cursors}");
    assert_eq!(pixel["at"]["tool"], "space", "{cursors}");
    at_work.wait_for_request().await;
    let areas = h.api.get(&cursors_route).await;
    assert!(
        areas
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["botId"] == main_id && c["area"] == "home frame"),
        "a bot at work rests where it said it works: {areas}"
    );
    at_work.release();
    let queued: Vec<String> = sqlx::query_scalar("SELECT path FROM space_local_jobs WHERE space_id=? AND state='waiting_for_device' ORDER BY path")
        .bind(&space_id).fetch_all(h.state.pool().as_ref()).await.unwrap();
    assert_eq!(queued, vec![frame, peer_frame]);
    h.stop().await;
}
