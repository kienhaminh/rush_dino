//! Spec and Workflow steps shared by the Spec E2E tests, with their evidence.
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::tool_llm::ToolHarness;

pub const LOGIN: &str =
    "# Login\n\n## Goal\nOperators sign in.\n\n## Scope\nPassword login only.\n\n\
## Acceptance criteria\n- AC-1: sessions expire after 30 minutes of inactivity.\n\
- AC-2: five failed attempts lock the account.\n- AC-3: lockouts are audited.\n";

pub struct Evidence(pub Vec<Value>);

impl Evidence {
    pub fn record(&mut self, case: &str, detail: Value) {
        let seq = self.0.len() + 1;
        self.0
            .push(json!({"seq": seq, "case": case, "detail": detail}));
    }

    /// Writes the manifest, events, replay command and checksums to
    /// `$CARGO_TARGET_TMPDIR/<folder>/`.
    pub fn write(&self, folder: &str, test: &str) {
        let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(folder);
        std::fs::create_dir_all(&dir).expect("evidence dir");
        let manifest = json!({
            "test": test,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "model": "recorded OpenAI-compatible stream (no live inference)",
            "runtimeHome": "disposable tempdirs, removed after the test",
            "events": self.0.len(),
        });
        let events: String = self.0.iter().map(|e| format!("{e}\n")).collect();
        let files = [
            (
                "manifest.json",
                serde_json::to_string_pretty(&manifest).unwrap() + "\n",
            ),
            ("events.jsonl", events),
            (
                "REPLAY.txt",
                format!("cargo test -p rushdino-server --test it {test} -- --nocapture\n"),
            ),
        ];
        let mut sums = String::new();
        for (name, content) in &files {
            std::fs::write(dir.join(name), content).expect("write evidence");
            sums.push_str(&format!(
                "{:x}  {name}\n",
                Sha256::digest(content.as_bytes())
            ));
        }
        std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
    }
}

fn node(id: &str, covers: &[&str], depends_on: &[&str]) -> Value {
    json!({"id": id, "capability": "agent", "instructions": format!("Implement {id}."),
           "dependsOn": depends_on, "inputs": [], "outputs": [], "timeoutSeconds": 60,
           "maxAttempts": 1, "covers": covers})
}

pub fn graph(specs: Value) -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Ship the login change",
        "criteria": ["The login change ships"],
        "maxConcurrency": 1,
        "specs": specs,
        "nodes": [node("expiry", &["login#AC-1"], &[]), node("lockout", &["login#AC-2"], &["expiry"])]
    })
}

pub async fn approve(h: &ToolHarness, project: &str, conversation: &str, content: &str) {
    h.tool(
        conversation,
        "spec",
        json!({"action": "draft", "slug": "login", "title": "Login", "content": content}),
    )
    .await;
    let submitted: Value = serde_json::from_str(
        &h.tool(
            conversation,
            "spec",
            json!({"action": "submit", "slug": "login"}),
        )
        .await,
    )
    .unwrap();
    let revision = submitted["revision"]["id"].as_str().unwrap();
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/login/revisions/{revision}/decision"),
            Some(json!({"decision": "approve"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

pub async fn create_workflow(h: &ToolHarness, conversation: &str, specs: Value) -> String {
    let created = h
        .tool(
            conversation,
            "workflow",
            json!({"action": "create", "graph": graph(specs)}),
        )
        .await;
    let created: Value = serde_json::from_str(&created).unwrap_or_else(|_| panic!("{created}"));
    created["workflowId"]
        .as_str()
        .expect("workflow id")
        .to_owned()
}

pub async fn start(h: &ToolHarness, id: &str) {
    let workflow = h.api.get(&format!("/api/workflows/{id}")).await;
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &format!("/api/workflows/{id}/commands"),
            Some(json!({"action": "start", "commandId": format!("start-{id}"), "expectedVersion": workflow["workflowVersion"]})),
        )
        .await;
    assert!(status.is_success(), "{body}");
}

/// The criteria the Verifier was last asked to score.
pub fn last_verifier_criteria(h: &ToolHarness) -> Value {
    h.llm
        .workflow_requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|r| {
            r["instructions"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Evaluate")
        })
        .map(|r| r["criteria"].clone())
        .expect("verifier request")
}

pub async fn wait_terminal(h: &ToolHarness, id: &str) -> Value {
    for _ in 0..400 {
        let workflow = h.api.get(&format!("/api/workflows/{id}")).await;
        if matches!(workflow["state"].as_str(), Some("completed" | "failed")) {
            return workflow;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("workflow {id} did not finish");
}
