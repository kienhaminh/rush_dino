//! Main's default harness (ADR 0045): a real HTTP turn sends only the basic tools, every schema
//! at once, and a system prompt that points at the `rushdino` CLI instead of RushDino tools.
//!
//! Failure modes this guards:
//! - Main still receives `task`, `project`, `command` or `tool_search` schemas;
//! - the prompt still asks Main to discover schemas with `tool_search`;
//! - switching `agent.tool_scope` through the config API does not reach the next turn;
//! - Memory is imported into the turn instead of loading passively: a related memory line must
//!   reach the model only as a short recall hint just before the user's message (ADR 0051);
//! - after an `edit` or `write` to code, the next request lacks the folder's fast checks, names
//!   a folder twice in one turn, reminds after a docs-only change, or keeps the reminder in
//!   later requests or the saved conversation (ADR 0058).

use crate::support;
use crate::support::signed::serve;

use std::sync::{Arc, Mutex};

use axum::{extract::State, http::header, response::IntoResponse, routing::post, Json, Router};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

type Captured = Arc<Mutex<Vec<Value>>>;

async fn reply(State(captured): State<Captured>, Json(body): Json<Value>) -> impl IntoResponse {
    captured.lock().unwrap().push(body);
    let chunk = json!({"id": "basic", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
}

fn tool_names(request: &Value) -> Vec<String> {
    let mut names: Vec<String> = request["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

fn system_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn main_turns_send_the_basic_tools_and_point_at_the_cli() {
    let captured: Captured = Arc::default();
    let mock = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(reply)))
            .with_state(captured.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "basic-mock".to_owned(),
        name: "basic-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![profile];
    config.chat_model_choice = Some(support::chat_on("basic-mock", "basic-model"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "basic-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The price page lists every plan in euros. PRIVATE_TAIL_MARKER\n",
    )
    .unwrap();
    let base = serve(app).await;
    let client = reqwest::Client::new();
    let patched = client
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"tool_scope": "basic"}}))
        .send()
        .await
        .expect("set tool scope");
    assert!(
        patched.status().is_success(),
        "{}",
        patched.text().await.unwrap()
    );

    let turn = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "Create a task to write the price page."}))
        .send()
        .await
        .expect("chat");
    assert!(turn.status().is_success(), "{}", turn.text().await.unwrap());

    let request = captured
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("provider request");
    let names = tool_names(&request);
    for basic in [
        "bash",
        "edit",
        "glob",
        "grep",
        "read",
        "write",
        "request_user_input",
    ] {
        assert!(
            names.iter().any(|name| name == basic),
            "{basic} missing: {names:?}"
        );
    }
    for gone in [
        "task",
        "project",
        "workflow",
        "command",
        "tool_search",
        "agent_team",
    ] {
        assert!(
            !names.iter().any(|name| name == gone),
            "{gone} still sent: {names:?}"
        );
    }
    let system = system_text(&request);
    assert!(system.contains("`rushdino` CLI in bash"), "{system}");
    assert!(!system.contains("Use tool_search"), "{system}");

    // Memory loads passively: only a recall hint, right before the user's message.
    assert!(
        !system.contains("PRIVATE_TAIL_MARKER"),
        "Memory was imported: {system}"
    );
    let messages = request["messages"].as_array().unwrap();
    let text = |message: &Value| message["content"].as_str().unwrap_or_default().to_owned();
    let last = messages.last().unwrap();
    assert!(
        text(last).contains("price page"),
        "the user's message stays last: {last}"
    );
    let hint = messages
        .iter()
        .find(|message| text(message).contains("## Recall hint"))
        .unwrap_or_else(|| panic!("no recall hint: {request}"));
    assert!(text(hint).contains("MEMORY.md"), "{hint}");
    assert!(text(hint).contains("rushdino memory search"), "{hint}");
    let hint_at = messages.iter().position(|message| message == hint).unwrap();
    assert!(
        hint_at + 3 >= messages.len(),
        "the hint sits at the tail: {request}"
    );
}

fn file(root: &std::path::Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// The verification reminders in a request's messages.
fn verify_notes(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| support::is_runtime_context(message))
        .map(support::text_of)
        .filter(|text| text.contains("## Verify the change"))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changing_code_reminds_the_next_request_of_the_folders_fast_checks_once() {
    let home = tempfile::tempdir().expect("home");
    let h = support::tool_llm::ToolHarness::start(home.path(), |_| {}).await;
    let code = home.path().join("code");
    std::fs::create_dir_all(code.join(".git")).unwrap();
    file(
        &code,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    file(
        &code,
        "crates/core/Cargo.toml",
        "[package]\nname = \"demo-core\"\n",
    );
    file(
        &code,
        "crates/core/src/lib.rs",
        "pub fn answer() -> u32 {\n    41\n}\n",
    );
    file(
        &code,
        "web/package.json",
        r#"{"scripts": {"lint": "eslint .", "test": "vitest run"}}"#,
    );
    file(&code, "web/bun.lock", "");
    let start = h.requests.lock().unwrap().len();

    let lib = "code/crates/core/src/lib.rs";
    let results = h
        .steps(
            "desktop",
            vec![
                vec![(
                    "write",
                    json!({"path": "code/web/src/app.ts", "content": "export const x = 1;\n"}),
                )],
                vec![("read", json!({"path": lib}))],
                vec![(
                    "edit",
                    json!({"path": lib, "oldText": "41", "newText": "42"}),
                )],
                vec![(
                    "edit",
                    json!({"path": lib, "oldText": "42", "newText": "43"}),
                )],
                vec![(
                    "write",
                    json!({"path": "code/crates/core/NOTES.md", "content": "# Notes\n"}),
                )],
            ],
        )
        .await;
    let requests: Vec<Value> = h.requests.lock().unwrap()[start..].to_vec();
    let notes: Vec<Vec<String>> = requests.iter().map(verify_notes).collect();
    let saved = h.api.get("/api/conversations/desktop").await.to_string();
    std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("basic_harness_verify_notes.json"),
        serde_json::to_string_pretty(&json!({"notes": notes, "results": results})).unwrap(),
    )
    .expect("write evidence");

    assert_eq!(results.len(), 5, "{results:?}");
    assert!(
        results
            .iter()
            .all(|r| !support::text_of(r).contains("error")),
        "{results:?}"
    );
    // The user's message, then one request after each of the five steps.
    assert_eq!(requests.len(), 6, "{notes:?}");
    assert!(notes[0].is_empty() && notes[2].is_empty(), "{notes:?}");
    let code = code.canonicalize().unwrap();
    let web = &notes[1];
    assert_eq!(web.len(), 1, "{notes:?}");
    assert!(
        web[0].contains(&format!("Changed code in {}", code.join("web").display())),
        "{web:?}"
    );
    assert!(web[0].contains("- `bun run lint`"), "{web:?}");
    assert!(
        !web[0].contains("bun run test"),
        "only fast checks: {web:?}"
    );
    let rust = &notes[3];
    assert_eq!(rust.len(), 1, "{notes:?}");
    assert!(
        rust[0].contains("- `cargo clippy --workspace --all-targets -- -D warnings`"),
        "{rust:?}"
    );
    assert!(rust[0].contains("- `cargo test -p demo-core`"), "{rust:?}");
    assert!(rust[0].contains("read any failure and fix it"), "{rust:?}");
    assert!(
        notes[4].is_empty(),
        "a folder is named once a turn: {notes:?}"
    );
    assert!(
        notes[5].is_empty(),
        "a docs-only change gets no reminder: {notes:?}"
    );

    // The reminder follows the tool result it is about and is never saved.
    let after_edit = requests[3]["messages"].as_array().unwrap();
    assert!(
        support::is_runtime_context(after_edit.last().unwrap()),
        "{after_edit:?}"
    );
    assert_eq!(after_edit[after_edit.len() - 2]["role"], "tool");
    assert!(!saved.contains("Verify the change"), "{saved}");
    h.stop().await;
}
