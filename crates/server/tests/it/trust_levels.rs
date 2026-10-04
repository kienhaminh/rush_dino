//! Trust levels gate an agent's shell commands and file writes, asking in Main's chat.
//!
//! - A teammate created after setup starts at L0: each `bash`, `write` and `edit` call becomes
//!   a question in the chat naming the teammate, even when it works under a delegation.
//! - Allow runs the call; Deny and a typed answer fail it with the reason the model sees.
//! - After five approvals the card offers to raise the level; taking it makes the agent L1,
//!   which asks only about a program it has not been allowed (`ls *`), never about a chained
//!   command, and can remember a program with "Always allow".
//! - L2, and Main by default, run without asking; a level set in Settings applies at once.
//!
//! Failure modes this guards:
//! - a call at L0 or L1 runs before anyone answered, or an answered Deny still runs it;
//! - the card lands in the delegate's own conversation instead of Main's chat, or misnames the agent;
//! - `ls; rm -rf x` rides on an approved `ls *`, or `dir/../x` on an approved `dir/**`;
//! - promotion is offered too early, or taking it leaves the level unchanged;
//! - L2 or Main still asks, or a level change needs a restart;
//! - a denial lowers the level, so one wrong click locks the agent out.
//!
//! Writes `trust_levels.json` to `$CARGO_TARGET_TMPDIR`.
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

async fn scout(h: &ToolHarness) {
    h.api
        .post(
            "/api/agents",
            json!({
                "name": "scout",
                "description": "Runs shell commands",
                "systemPrompt": "You are Scout, a teammate.",
                "tools": "read, write, edit, bash, agent_inbox",
                "create": true,
            }),
        )
        .await;
}

async fn levels(h: &ToolHarness, agent: &str) -> (u64, u64) {
    let listed = h.api.get("/api/agents/trust").await;
    let row = listed["items"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["agentId"] == agent))
        .unwrap_or_else(|| panic!("{agent} in {listed}"));
    (
        row["shell"].as_u64().expect("shell"),
        row["files"].as_u64().expect("files"),
    )
}

async fn set_level(h: &ToolHarness, agent: &str, category: &str, level: u8) {
    h.api
        .send(
            Method::PATCH,
            &format!("/api/agents/{agent}/trust"),
            json!({"category": category, "level": level}),
        )
        .await;
}

/// Main delegates one task to Scout, who makes each step's calls in turn.
async fn start(h: &ToolHarness, steps: Vec<Vec<(&str, Value)>>) -> String {
    let steps: Vec<Vec<Value>> = steps
        .into_iter()
        .map(|calls| {
            calls
                .into_iter()
                .map(|(tool, args)| json!({"tool": tool, "args": args}))
                .collect()
        })
        .collect();
    let task = json!({"steps": steps}).to_string();
    let message = json!({"tool": "delegate", "args": {"agent_name": "scout", "task": task}});
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": message.to_string(), "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    run["id"].as_str().expect("run id").to_owned()
}

/// Answers each question the run asks with the next of `decisions`, until the run completes;
/// returns the questions in the order they were asked.
async fn drive(h: &ToolHarness, run: &str, decisions: &[&str]) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut cards = Vec::new();
    loop {
        let pending = h.api.get("/api/input-requests").await;
        if let Some(card) = pending["items"].as_array().and_then(|items| items.first()) {
            let decision = decisions
                .get(cards.len())
                .unwrap_or_else(|| panic!("a question nobody expected: {card}"));
            let (status, answered) = h
                .api
                .call(
                    Method::POST,
                    &format!(
                        "/api/input-requests/{}",
                        card["requestId"].as_str().expect("request id")
                    ),
                    Some(json!({"status": "submitted", "values": {"decision": decision}})),
                )
                .await;
            assert!(status.is_success(), "{answered}");
            cards.push(card.clone());
            continue;
        }
        let waited = h
            .api
            .get(&format!(
                "/api/runs/{run}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        let state = waited["state"].as_str().unwrap_or_default().to_owned();
        if matches!(state.as_str(), "completed" | "failed" | "aborted") {
            assert_eq!(state, "completed", "run {run}");
            break;
        }
        assert!(Instant::now() < deadline, "run {run} stuck in {state}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(cards.len(), decisions.len(), "questions asked: {cards:?}");
    cards
}

fn spec(card: &Value) -> &Value {
    &card["payload"]["spec"]
}

fn options(card: &Value) -> Vec<String> {
    spec(card)["fields"][0]["options"]
        .as_array()
        .expect("options")
        .iter()
        .map(|option| option["value"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn labels(card: &Value) -> Vec<String> {
    spec(card)["fields"][0]["options"]
        .as_array()
        .expect("options")
        .iter()
        .map(|option| option["label"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// What Scout's tools returned to its model in the latest delegation.
fn scout_results(h: &ToolHarness) -> Vec<String> {
    let requests = h.requests.lock().unwrap();
    let scout = requests
        .iter()
        .rfind(|request| {
            request["messages"][0]["content"]
                .as_str()
                .is_some_and(|system| system.contains("You are Scout"))
        })
        .expect("a request made as Scout");
    scout["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect()
}

fn ran(results: &[String], marker: &str) -> bool {
    results
        .iter()
        .any(|result| result.contains(marker) && !result.starts_with("[tool_error"))
}

fn failed_with(results: &[String], text: &str) -> bool {
    results
        .iter()
        .any(|result| result.starts_with("[tool_error") && result.contains(text))
}

#[tokio::test]
async fn a_new_agent_asks_before_each_call_and_obeys_the_answer() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    scout(&h).await;
    assert_eq!(levels(&h, "scout").await, (0, 0));
    assert_eq!(levels(&h, "main").await, (2, 2));

    let run = start(
        &h,
        vec![
            vec![("bash", json!({"command": "echo allowed-one"}))],
            vec![("bash", json!({"command": "echo denied-two"}))],
            vec![("bash", json!({"command": "echo typed-three"}))],
            vec![(
                "write",
                json!({"path": "trust/note.md", "content": "hello"}),
            )],
            vec![("bash", json!({"command": "echo skipped-five"}))],
        ],
    )
    .await;
    let cards = drive(
        &h,
        &run,
        &["allow", "deny", "use ls instead", "allow", "deny"],
    )
    .await;

    let first = &cards[0];
    assert_eq!(first["conversationId"], "desktop", "{first}");
    assert_eq!(spec(first)["title"], "Scout wants to run a shell command");
    assert_eq!(spec(first)["description"], "echo allowed-one");
    assert_eq!(
        options(first),
        ["allow", "deny"],
        "no pattern to remember at L0"
    );
    let write = &cards[3];
    assert_eq!(spec(write)["title"], "Scout wants to change a file");
    assert_eq!(spec(write)["description"], "trust/note.md");
    assert_eq!(write["conversationId"], "desktop", "{write}");

    let results = scout_results(&h);
    assert!(ran(&results, "allowed-one"), "{results:?}");
    assert!(!ran(&results, "denied-two"), "{results:?}");
    assert!(
        failed_with(&results, "The operator denied this shell command"),
        "{results:?}"
    );
    assert!(failed_with(&results, "use ls instead"), "{results:?}");
    assert!(!ran(&results, "skipped-five"), "{results:?}");
    assert!(
        results
            .iter()
            .any(|result| result.contains("trust/note.md") && !result.starts_with("[tool_error")),
        "the allowed write ran: {results:?}"
    );
    assert_eq!(
        levels(&h, "scout").await,
        (0, 0),
        "a denial never lowers a level"
    );

    write_artifact(
        "trust_levels.json",
        &json!({"cards": cards, "scoutResults": results}),
    );
    h.stop().await;
}

#[tokio::test]
async fn five_approvals_offer_a_promotion_to_ask_only_about_new_programs() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    scout(&h).await;

    let early: Vec<Vec<(&str, Value)>> = (1..=5)
        .map(|n| vec![("bash", json!({"command": format!("echo early-{n}")}))])
        .collect();
    let run = start(&h, early).await;
    let cards = drive(&h, &run, &["allow"; 5]).await;
    for card in &cards {
        assert!(!options(card).contains(&"promote".to_owned()), "{card}");
    }

    let run = start(
        &h,
        vec![vec![("bash", json!({"command": "echo sixth-asks"}))]],
    )
    .await;
    let sixth = drive(&h, &run, &["promote"]).await;
    assert_eq!(options(&sixth[0]), ["allow", "promote", "deny"]);
    assert_eq!(
        labels(&sixth[0])[1],
        "Allow, and ask Scout only about new commands from now on"
    );
    assert_eq!(levels(&h, "scout").await, (1, 0));

    let run = start(
        &h,
        vec![
            vec![("bash", json!({"command": "echo known-program"}))],
            vec![("bash", json!({"command": "ls /"}))],
            vec![("bash", json!({"command": "ls -a /"}))],
            vec![("bash", json!({"command": "ls /; echo chained-rm"}))],
        ],
    )
    .await;
    let cards = drive(&h, &run, &["always", "deny"]).await;
    assert_eq!(spec(&cards[0])["description"], "ls /");
    assert_eq!(options(&cards[0]), ["allow", "always", "deny"]);
    assert_eq!(labels(&cards[0])[1], "Always allow `ls *`");
    assert_eq!(spec(&cards[1])["description"], "ls /; echo chained-rm");
    assert_eq!(
        options(&cards[1]),
        ["allow", "deny"],
        "a chained command offers no pattern"
    );

    let results = scout_results(&h);
    assert!(ran(&results, "known-program"), "{results:?}");
    assert!(!ran(&results, "chained-rm"), "{results:?}");
    assert_eq!(levels(&h, "scout").await, (1, 0));

    h.stop().await;
}

#[tokio::test]
async fn a_level_set_in_settings_applies_at_once() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    scout(&h).await;

    set_level(&h, "scout", "shell", 2).await;
    set_level(&h, "scout", "files", 2).await;
    assert_eq!(levels(&h, "scout").await, (2, 2));
    let run = start(
        &h,
        vec![
            vec![("bash", json!({"command": "echo free-shell"}))],
            vec![("write", json!({"path": "trust/free.md", "content": "x"}))],
        ],
    )
    .await;
    drive(&h, &run, &[]).await;
    assert!(ran(&scout_results(&h), "free-shell"));

    let main = h
        .tool(
            "desktop",
            "bash",
            json!({"command": "echo main-never-asks"}),
        )
        .await;
    assert!(main.contains("main-never-asks"), "{main}");

    set_level(&h, "scout", "shell", 0).await;
    assert_eq!(levels(&h, "scout").await, (0, 2));
    let run = start(
        &h,
        vec![
            vec![("bash", json!({"command": "echo asks-again"}))],
            vec![("write", json!({"path": "trust/free.md", "content": "y"}))],
        ],
    )
    .await;
    let cards = drive(&h, &run, &["deny"]).await;
    assert_eq!(
        spec(&cards[0])["title"],
        "Scout wants to run a shell command"
    );

    for (agent, body, status) in [
        (
            "scout",
            json!({"category": "network", "level": 1}),
            StatusCode::BAD_REQUEST,
        ),
        (
            "scout",
            json!({"category": "shell", "level": 3}),
            StatusCode::BAD_REQUEST,
        ),
        (
            "nobody",
            json!({"category": "shell", "level": 1}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (got, response) = h
            .api
            .call(
                Method::PATCH,
                &format!("/api/agents/{agent}/trust"),
                Some(body),
            )
            .await;
        assert_eq!(got, status, "{agent}: {response}");
    }

    h.stop().await;
}
