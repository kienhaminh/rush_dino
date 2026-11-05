//! Approved Guidance reaches every prompt by scope, from the Epoch its run is bound to and in
//! that Epoch's cached system prompt (ADR 0035, #318):
//! - a Project's PM gets that Project's Guidance.
//!
//! Schema 4 Workflow nodes are scripts and send no prompt (ADR 0036), so they get no Guidance.
//!
//! Guidance is seeded as active rows in `derived_records`, which is what an approved dream
//! leaves. A PM run needs a legacy PM assignment seeded in SQL and so the in-process
//! [`ToolHarness`]; the dream harness runs the server as a child process.
//!
//! Failure scenarios this E2E guards:
//! - the PM's Epoch holds the Project's Guidance but its prompt leaves it out;
//! - Guidance reaches the PM outside the cached system prompt, or from another Project.
//!
//! Writes `$CARGO_TARGET_TMPDIR/guidance_delivery.json`.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    legacy_pm::seed_legacy_request, server::write_artifact, text_of, tool_llm::ToolHarness,
};

const GLOBAL: &str = "When writing summaries, write them in English.";
const ATLAS: &str = "When committing Atlas code, run cargo fmt first.";
const OTHER: &str = "When touching the Borealis map, keep tiles square.";

/// Stores an active Guidance item of `claim_scope` written by the dream of `scope`.
async fn guide(h: &ToolHarness, scope: &str, claim_scope: &str, target: &str, text: &str) {
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,\
         target,text,status,version,created_at,updated_at) VALUES (?,?,'guidance','team',?,?,\
         'positive',?,?,'active',1,strftime('%Y-%m-%dT%H:%M:%fZ','now'),\
         strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(scope)
    .bind(text)
    .bind(claim_scope)
    .bind(target)
    .bind(text)
    .execute(h.state.pool().as_ref())
    .await
    .expect("active Guidance");
}

fn system(request: &Value) -> String {
    text_of(&request["messages"][0])
}

fn outside_system(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .skip(1)
        .map(text_of)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The provider request whose last user message is exactly `content`.
fn request_with(h: &ToolHarness, content: &str) -> Value {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .find(|request| {
            request["messages"]
                .as_array()
                .and_then(|messages| messages.iter().rfind(|m| m["role"] == "user"))
                .is_some_and(|last| text_of(last) == content)
        })
        .cloned()
        .unwrap_or_else(|| panic!("no request asked {content}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guidance_reaches_the_pm_by_scope() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {
        rushdino_common::starter_team::seed(home.path()).expect("shared teammates");
    })
    .await;
    let atlas_root = home.path().join("atlas");
    std::fs::create_dir_all(&atlas_root).expect("Atlas root");
    let atlas = h
        .api
        .post(
            "/api/projects",
            json!({"name": "Atlas", "path": atlas_root}),
        )
        .await["id"]
        .as_str()
        .expect("Atlas id")
        .to_owned();
    let (borealis, _) = h.create_project("Borealis").await;
    guide(&h, "global", "global", "main", GLOBAL).await;
    guide(&h, &atlas, &format!("project:{atlas}"), "project", ATLAS).await;
    guide(
        &h,
        &borealis,
        &format!("project:{borealis}"),
        "project",
        OTHER,
    )
    .await;

    // The PM: its Project's Guidance only, in the system prompt.
    let (_, _, run, message) = seed_legacy_request(&h, &atlas, "atlas").await;
    let task = "Review the Atlas plan";
    sqlx::query("UPDATE agent_messages SET content=?,state='pending' WHERE id=?")
        .bind(task)
        .bind(&message)
        .execute(h.state.pool().as_ref())
        .await
        .expect("admitted legacy task");
    let (status, completed) = h
        .api
        .call(
            Method::GET,
            &format!("/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"),
            None,
        )
        .await;
    assert!(status.is_success(), "{completed}");
    assert_eq!(completed["state"], "completed", "{completed}");
    let pm = request_with(&h, task);
    let pm_system = system(&pm);
    assert!(
        pm_system.contains(ATLAS),
        "the PM gets its Project's Guidance: {pm_system}"
    );
    assert!(
        !pm_system.contains(GLOBAL) && !pm_system.contains(OTHER),
        "the PM gets no other Guidance: {pm_system}"
    );
    assert!(!outside_system(&pm).contains(ATLAS), "{pm:#}");

    write_artifact("guidance_delivery.json", &json!({"pmSystem": pm_system}));
    h.stop().await;
}
