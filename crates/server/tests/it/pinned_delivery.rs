//! Pinned instructions reach Main's current conversation and every brief at once, outside the
//! cache-stable system prefix, and the Epoch when it next refreshes (ADR 0035, #314).
//!
//! Failure scenarios this E2E guards:
//! - a new pin waits for the next Epoch instead of reaching Main's next turn;
//! - delivering a pin rewrites the system prompt, so the cached prefix changes mid-Epoch;
//! - a superseded or removed pin still reaches Main;
//! - a refreshed Epoch carries the pins and the turn repeats them in a context message;
//! - a Project's pin reaches another Project's brief or a global delegation, or a global pin
//!   is missing from a Project's brief;
//! - the configured budget is ignored, or a pin is cut to fit it;
//! - a global pin that a Project's own pins leave out of its briefs is not reported for it;
//! - Main answers from a Project's result without the current pins;
//! - removing every pin leaves Main following the ones its Epoch froze.
//!
//! Writes `$CARGO_TARGET_TMPDIR/pinned_delivery.json`.
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::text_of;
use crate::support::{
    project_evidence::wait_for_project_results, server::write_artifact, tool_llm::ToolHarness,
};

const PINS: &str = "/api/pinned-instructions";
const GLOBAL: &str = "Answer in Vietnamese.";
const ATLAS: &str = "Atlas: run cargo fmt before every commit.";
const BOREALIS: &str = "Borealis: never use unsafe blocks.";

/// Starts a run of `message` in `desktop`, for `project` when given, and waits for it.
async fn run(h: &ToolHarness, message: &str, project: Option<&str>) {
    let mut payload = json!({"message": message, "conversationId": "desktop"});
    if let Some(project) = project {
        payload["projectId"] = json!(project);
    }
    let (status, run) = h.api.call(Method::POST, "/api/runs", Some(payload)).await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id").to_owned();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let waited = h
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        let state = waited["state"].as_str().unwrap_or_default();
        if matches!(state, "completed" | "failed" | "aborted") {
            assert_eq!(state, "completed", "{waited}");
            if project.is_some() {
                // Main answers from the Project's result before the next turn.
                wait_for_project_results(&h.api, &[id]).await;
            }
            return;
        }
        assert!(
            Instant::now() < deadline,
            "run of {message} stuck in {state}"
        );
    }
}

/// The first recorded request whose messages contain `marker` outside the system prompt.
fn request_with(h: &ToolHarness, marker: &str) -> Value {
    find_request(h, |request| context_and_input(request).contains(marker))
        .unwrap_or_else(|| panic!("no request carries {marker}"))
}

fn find_request(h: &ToolHarness, matches: impl Fn(&Value) -> bool) -> Option<Value> {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .find(|request| matches(request))
        .cloned()
}

/// The brief of the first request that matches, waiting for runs that start after the turn.
async fn brief_where(h: &ToolHarness, matches: impl Fn(&Value) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(request) = find_request(h, &matches) {
            return context(&request);
        }
        if Instant::now() > deadline {
            let requests = h.requests.lock().unwrap();
            let seen: Vec<String> = requests.iter().map(context_and_input).collect();
            panic!("no brief matched among {seen:#?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A Project run's brief: the request carrying `marker` with a `## Project` section.
async fn project_brief(h: &ToolHarness, marker: &str) -> String {
    brief_where(h, |request| {
        let text = context_and_input(request);
        text.contains(marker) && text.contains("## Project\n")
    })
    .await
}

fn context_and_input(request: &Value) -> String {
    request["messages"]
        .as_array()
        .map(|messages| {
            messages
                .iter()
                .skip(1)
                .map(text_of)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn system(request: &Value) -> String {
    text_of(&request["messages"][0])
}

/// The request's text outside the system prompt and the user's own last message.
fn context(request: &Value) -> String {
    let messages = request["messages"].as_array().expect("messages");
    let last_user = messages.iter().rposition(|m| m["role"] == "user");
    messages
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(index, _)| Some(*index) != last_user)
        .map(|(_, message)| text_of(message))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn pin(h: &ToolHarness, text: &str, attribute: &str, project: Option<&str>) -> Value {
    h.api
        .post(
            PINS,
            json!({"text": text, "attribute": attribute, "projectId": project}),
        )
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pins_reach_main_and_briefs_within_their_scope() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |config| {
        config.prompt.pinned_instructions_max_chars = 90;
    })
    .await;
    let (atlas, _) = h.create_project("Atlas").await;
    let (borealis, _) = h.create_project("Borealis").await;

    // The delegate exists before Main's Epoch binds, so Main may delegate to it.
    h.api
        .post(
            "/api/agents",
            json!({"name": "scout", "description": "Looks things up",
                   "systemPrompt": "You are Scout, a teammate.", "tools": "read, agent_inbox",
                   "inboxEnabled": true, "create": true}),
        )
        .await;

    // Main: the first turn binds an Epoch without pins.
    run(&h, "turn one", None).await;
    let before = request_with(&h, "turn one");
    assert!(!context(&before).contains(GLOBAL));

    let replaced = pin(&h, "Answer in English.", "response language", None).await;
    pin(&h, GLOBAL, "reply language", None).await;
    pin(&h, ATLAS, "commit checks", Some(&atlas)).await;
    pin(&h, BOREALIS, "unsafe code", Some(&borealis)).await;
    run(&h, "turn two", None).await;
    let after = request_with(&h, "turn two");
    assert_eq!(system(&before), system(&after), "the cached prefix changed");
    let main_context = context(&after);
    assert!(main_context.contains(GLOBAL), "{main_context}");
    assert!(
        !main_context.contains("Answer in English."),
        "{main_context}"
    );
    assert!(!main_context.contains(ATLAS) && !main_context.contains(BOREALIS));
    let conversation = h.api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(conversation["pendingChanges"], true, "{conversation}");

    // Briefs: each Project's run gets its own pins and the global ones only.
    run(&h, "build the atlas search", Some(&atlas)).await;
    let atlas_brief = project_brief(&h, "build the atlas search").await;
    assert!(
        atlas_brief.contains(ATLAS) && atlas_brief.contains(GLOBAL),
        "{atlas_brief}"
    );
    assert!(!atlas_brief.contains(BOREALIS), "{atlas_brief}");
    // Main answers from the Project's result under the current pins too.
    let synthesis = brief_where(&h, |request| {
        context_and_input(request).contains("\"request\":\"build the atlas search\"")
    })
    .await;
    assert!(synthesis.contains(GLOBAL), "{synthesis}");
    run(&h, "build the borealis map", Some(&borealis)).await;
    let borealis_brief = project_brief(&h, "build the borealis map").await;
    assert!(
        borealis_brief.contains(BOREALIS) && borealis_brief.contains(GLOBAL),
        "{borealis_brief}"
    );
    assert!(!borealis_brief.contains(ATLAS), "{borealis_brief}");

    // A delegation from Main carries global pins, never a Project's.
    let delegate = json!({"tool": "delegate",
        "args": {"agent_name": "scout", "task": "scout the delegated task"}});
    run(&h, &delegate.to_string(), None).await;
    let delegated_brief =
        brief_where(&h, |request| system(request).contains("You are Scout")).await;
    assert!(delegated_brief.contains(GLOBAL), "{delegated_brief}");
    assert!(!delegated_brief.contains(ATLAS) && !delegated_brief.contains(BOREALIS));

    // So does an inbox message from Main; a delegation inside a Project carries its pins.
    let inbox = json!({"tool": "agent_inbox", "args": {"action": "send", "from": "main",
        "to": "scout", "content": "scout inbox ping"}});
    run(&h, &inbox.to_string(), None).await;
    let inbox_brief = brief_where(&h, |request| {
        system(request).contains("You are Scout")
            && context_and_input(request).contains("scout inbox ping")
    })
    .await;
    assert!(inbox_brief.contains(GLOBAL), "{inbox_brief}");
    assert!(!inbox_brief.contains(ATLAS) && !inbox_brief.contains(BOREALIS));
    let delegate = json!({"tool": "delegate",
        "args": {"agent_name": "scout", "task": "scout the atlas task"}});
    run(&h, &delegate.to_string(), Some(&atlas)).await;
    let project_delegated = brief_where(&h, |request| {
        system(request).contains("You are Scout")
            && context_and_input(request).contains("scout the atlas task")
    })
    .await;
    assert!(
        project_delegated.contains(ATLAS) && project_delegated.contains(GLOBAL),
        "{project_delegated}"
    );
    assert!(!project_delegated.contains(BOREALIS), "{project_delegated}");

    // The budget keeps whole pins, newest first: a long new one leaves the older one out.
    let long = "When you write a release note, list the breaking changes first, then fixes.";
    pin(&h, long, "release notes", None).await;
    run(&h, "turn three", None).await;
    let budgeted = context(&request_with(&h, "turn three"));
    assert!(budgeted.contains(long), "{budgeted}");
    assert!(!budgeted.contains(GLOBAL), "over budget: {budgeted}");
    let listed = h.api.get(&format!("{PINS}?scope=global")).await;
    // Each Project's own pins use its budget first: the long pin reaches Main but neither
    // Project, while the one Main leaves out still fits beside each Project's pin.
    let mut projects = vec![atlas.clone(), borealis.clone()];
    projects.sort();
    let delivered: Vec<(String, bool, Value)> = listed["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pin| {
            (
                pin["text"].as_str().unwrap().to_owned(),
                pin["delivered"] == true,
                pin["crowdedOutIn"].clone(),
            )
        })
        .collect();
    assert_eq!(
        delivered,
        [
            (GLOBAL.to_owned(), false, json!([])),
            (long.to_owned(), true, json!(projects)),
        ],
        "{listed}"
    );
    let atlas_pins = h.api.get(&format!("{PINS}?projectId={atlas}")).await;
    assert_eq!(
        atlas_pins["pins"][0]["crowdedOutIn"],
        json!([]),
        "{atlas_pins}"
    );

    // A removed pin stops reaching Main.
    let long_id = listed["pins"][1]["id"].as_str().unwrap().to_owned();
    let (status, _) = h
        .api
        .call(Method::DELETE, &format!("{PINS}/{long_id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    run(&h, "turn four", None).await;
    let removed = context(&request_with(&h, "turn four"));
    assert!(
        !removed.contains(long) && removed.contains(GLOBAL),
        "{removed}"
    );

    // After a reset the new Epoch carries the pins, and no context message repeats them.
    h.api.post("/api/sessions/desktop/reset", json!({})).await;
    run(&h, "turn five", None).await;
    let refreshed = request_with(&h, "turn five");
    assert!(
        system(&refreshed).contains(GLOBAL),
        "{}",
        system(&refreshed)
    );
    assert!(
        !context(&refreshed).contains(GLOBAL),
        "{}",
        context(&refreshed)
    );

    // Once the user removes every pin, Main is told to stop following the frozen ones.
    let global_id = h.api.get(&format!("{PINS}?scope=global")).await["pins"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, _) = h
        .api
        .call(Method::DELETE, &format!("{PINS}/{global_id}"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    run(&h, "turn six", None).await;
    let emptied = request_with(&h, "turn six");
    assert_eq!(
        system(&emptied),
        system(&refreshed),
        "the cached prefix changed"
    );
    let notice = context(&emptied);
    assert!(
        notice.contains("## Pinned instructions") && notice.contains("removed"),
        "{notice}"
    );

    write_artifact(
        "pinned_delivery.json",
        &json!({
            "replaced": replaced,
            "mainContext": main_context,
            "atlasBrief": atlas_brief,
            "borealisBrief": borealis_brief,
            "delegatedBrief": delegated_brief,
            "inboxBrief": inbox_brief,
            "projectDelegatedBrief": project_delegated,
            "removedNotice": notice,
            "budgeted": budgeted,
            "listed": listed,
            "refreshedSystem": system(&refreshed),
        }),
    );
    h.stop().await;
}
