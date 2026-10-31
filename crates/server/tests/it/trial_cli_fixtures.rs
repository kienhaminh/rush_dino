//! CLI fixtures in a Trial (ADR 0055), over the HTTP API with a mock OpenAI model whose
//! agent runs `rushdino` commands through `bash`:
//! - a call a fixture matches gets the fixture's stdout and exit code as the `bash` result;
//! - a call no fixture matches fails closed with a message naming the command, and changes
//!   nothing in the live home (no Spec draft appears);
//! - the Trial records every call with the fixture that answered, and lists the `expect`
//!   fixtures the agent never ran under `missed`;
//! - an input with a malformed CLI fixture is refused before any Trial is queued.
//!
//! Writes the input, Trial and `bash` results to `$CARGO_TARGET_TMPDIR/trial_cli_fixtures.json`.
//!
//! Failure modes this guards:
//! - a `rushdino` call inside a Trial reaches the real server or mutates live state;
//! - an unmatched call succeeds silently or with an empty answer;
//! - the Trial loses its call record when its home is removed;
//! - CLI fixtures are dropped between the request, the stored input and the Trial.
use crate::support;

use std::sync::Arc;

use axum::{extract::State, http::Method, http::StatusCode, routing::post, Json, Router};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use support::{
    server::{open_db, write_artifact},
    signed::serve,
    text_of,
};

use super::experiment_trials::{
    profile, run_input, secret, send, sse, tool_call, tool_results, variant_model,
};

const HIT: &str = "rushdino project spec get --project p1 login --json";
const MISS: &str = "rushdino project spec draft --project p1 login --file spec.md --json";

async fn completions(State(_): State<Arc<()>>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let tools_run = messages.iter().filter(|m| m["role"] == "tool").count();
    let first_user = messages
        .iter()
        .find(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .map(text_of)
        .unwrap_or_default();
    if first_user.starts_with("spec work") && tools_run == 0 {
        return sse(
            vec![
                tool_call("bash", json!({"command": HIT})),
                tool_call("bash", json!({"command": MISS})),
            ],
            "",
        );
    }
    sse(vec![], "done")
}

#[tokio::test]
async fn trial_cli_calls_get_fixtures_fail_closed_and_are_recorded() {
    let home = tempfile::tempdir().expect("temp home");
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(Arc::new(())),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("default config");
    config.profiles = vec![profile("mock-a", &base)];
    config.chat_model_choice = Some(support::chat_on("mock-a", variant_model("mock-a")));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert("mock-a".to_owned(), secret());
    let app = support::build_test_app(home.path(), config, credentials).await;
    let pool = open_db(home.path()).await;

    let (status, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "CLI fixtures"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{experiment}");
    let exp = experiment["id"].as_str().expect("experiment id").to_owned();
    let (status, variant) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp}/variants"),
        json!({"name": "A", "spec": {
            "profileId": "mock-a",
            "model": variant_model("mock-a"),
            "tools": ["bash"],
        }}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{variant}");

    let (status, refused) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp}/trials"),
        json!({"input": "spec work", "repeats": 1, "cli": [{"command": "git status"}]}),
    )
    .await;
    assert!(status.is_client_error(), "{status} {refused}");

    let login = json!({"slug": "login", "revisions": [{"number": 1, "state": "approved", "criteria": ["AC-1"]}]});
    let view = run_input(
        &app,
        &exp,
        json!({"input": "spec work", "repeats": 1, "cli": [
            {"command": "rushdino project spec get login", "stdout": login, "expect": true},
            {"command": "rushdino project spec submit", "expect": true},
        ]}),
    )
    .await;
    assert_eq!(
        view["input"]["cli"].as_array().map(Vec::len),
        Some(2),
        "{view}"
    );
    let trial = &view["trials"][0];
    assert_eq!(trial["status"], "completed", "{trial}");

    let results = tool_results(&pool, trial["conversationId"].as_str().unwrap()).await;
    assert_eq!(results.len(), 2, "{results:?}");
    let hit = results
        .iter()
        .find(|r| r.contains("\"slug\":\"login\""))
        .expect("fixture output");
    assert!(hit.starts_with("status: exit status: 0\n"), "{hit}");
    let miss = results
        .iter()
        .find(|r| r.contains("no CLI fixture"))
        .expect("fail-closed result");
    assert!(miss.starts_with("status: exit status: 1\n"), "{miss}");
    assert!(miss.contains(&format!("matches `{MISS}`")), "{miss}");
    assert!(miss.contains("never reaches the RushDino server"), "{miss}");

    let cli = &trial["cli"];
    let calls = cli["calls"].as_array().expect("recorded calls");
    assert_eq!(calls.len(), 2, "{cli}");
    let by_command = |command: &str| {
        calls
            .iter()
            .find(|c| c["command"] == command)
            .unwrap_or_else(|| panic!("{command} not recorded: {cli}"))
    };
    assert_eq!(by_command(HIT)["fixture"], 0);
    assert_eq!(by_command(HIT)["exitCode"], 0);
    assert_eq!(by_command(MISS)["fixture"], Value::Null);
    assert_eq!(by_command(MISS)["exitCode"], 1);
    assert_eq!(by_command(HIT)["argv"][0], "project");
    assert_eq!(cli["missed"], json!(["rushdino project spec submit"]));

    let drafts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM spec_revisions")
        .fetch_one(&pool)
        .await
        .expect("spec revisions");
    assert_eq!(drafts, 0, "a Trial's CLI call changed live Specs");
    let trial_id = trial["id"].as_str().unwrap();
    assert!(!home
        .path()
        .join("trials")
        .join(trial_id)
        .join("home")
        .exists());

    write_artifact(
        "trial_cli_fixtures.json",
        &json!({"input": view["input"], "trial": trial, "bash": results}),
    );
}
