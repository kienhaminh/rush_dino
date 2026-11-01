//! Runs one `bash` call as Main and answers the questions it asks.
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{json, Value};

use super::signed::Signed;

/// Sends `body` to `path` from Main's shell in the desktop conversation with the shell's caller
/// token, as `rushdino` does there (ADR 0061), and returns the server's JSON answer. Any risk
/// check the command meets (none under the fence, every time without it) is allowed.
pub async fn call_from_main_shell(api: &Signed, method: Method, path: &str, body: Value) -> Value {
    let dir = tempfile::tempdir().expect("temp dir");
    let request = dir.path().join("request.json");
    let response = dir.path().join("response.json");
    std::fs::write(&request, body.to_string()).expect("write request");
    let command = format!(
        "curl -sS -X {method} -H \"x-rushdino-caller-token: $RUSHDINO_CALLER_TOKEN\" \
         -H 'content-type: application/json' --data-binary @{request} -o {response} {base}{path}",
        method = method.as_str(),
        request = request.display(),
        response = response.display(),
        base = api.base,
    );
    let steps = json!({"steps": [[{"tool": "bash", "args": {"command": command}}]]});
    let (status, run) = api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": steps.to_string(), "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id").to_owned();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let pending = api.get("/api/input-requests").await;
        for card in pending["items"].as_array().into_iter().flatten() {
            if !card.to_string().contains("RUSHDINO_CALLER_TOKEN") {
                continue;
            }
            let (status, answered) = api
                .call(
                    Method::POST,
                    &format!(
                        "/api/input-requests/{}",
                        card["requestId"].as_str().expect("request id")
                    ),
                    Some(json!({"status": "submitted", "values": {"decision": "allow"}})),
                )
                .await;
            assert!(status.is_success(), "{answered}");
        }
        let waited = api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        let state = waited["state"].as_str().unwrap_or_default().to_owned();
        if matches!(state.as_str(), "completed" | "failed" | "aborted") {
            assert_eq!(state, "completed", "run {id}");
            break;
        }
        assert!(Instant::now() < deadline, "run {id} stuck in {state}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let text = std::fs::read_to_string(&response).expect("the shell's call answered");
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("JSON answer: {text}"))
}

/// Runs `command` through the `bash` tool in a run of Main, answers each question it asks with the next
/// of `decisions`, and returns the question cards in the order they were asked.
pub async fn run_bash(api: &Signed, command: &str, decisions: &[&str]) -> Vec<Value> {
    let steps = json!({"steps": [[{"tool": "bash", "args": {"command": command}}]]});
    let (status, run) = api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": steps.to_string(), "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id").to_owned();
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut cards = Vec::new();
    loop {
        let pending = api.get("/api/input-requests").await;
        if let Some(card) = pending["items"].as_array().and_then(|items| items.first()) {
            let decision = decisions
                .get(cards.len())
                .unwrap_or_else(|| panic!("a question nobody expected: {card}"));
            let (status, answered) = api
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
        let waited = api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
            ))
            .await;
        let state = waited["state"].as_str().unwrap_or_default().to_owned();
        if matches!(state.as_str(), "completed" | "failed" | "aborted") {
            assert_eq!(state, "completed", "run {id}");
            break;
        }
        assert!(Instant::now() < deadline, "run {id} stuck in {state}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(cards.len(), decisions.len(), "questions asked: {cards:?}");
    cards
}
