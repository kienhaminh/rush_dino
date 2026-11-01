//! Spec and Workflow steps shared by the Spec E2E tests, with their evidence.
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    tool_llm::ToolHarness,
    two_part_workflow::{script_graph, script_node},
};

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
    let mut node = script_node(id, depends_on, &format!("Implemented {id}."), 60);
    node["covers"] = json!(covers);
    node
}

/// A schema 4 Workflow bound to `specs`, covering login AC-1 and AC-2.
pub fn graph(specs: Value) -> Value {
    let mut graph = script_graph(
        "Ship the login change",
        &["The login change ships"],
        vec![
            node("expiry", &["login#AC-1"], &[]),
            node("lockout", &["login#AC-2"], &["expiry"]),
        ],
    );
    graph["specs"] = specs;
    graph
}

pub async fn approve(h: &ToolHarness, project: &str, _conversation: &str, content: &str) {
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/login/draft"),
            Some(json!({"title": "Login", "content": content})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, submitted) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/login/submit"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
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

/// Creates the Spec-bound Workflow from a Project Main `conversation`, naming
/// that Project.
pub async fn create_workflow(h: &ToolHarness, conversation: &str, specs: Value) -> String {
    let project = conversation
        .strip_prefix("project-main-")
        .expect("a Project Main conversation");
    let (status, created) = h
        .api
        .call(
            Method::POST,
            "/api/workflows",
            Some(json!({
                "commandId": format!("create-{project}-{}", uuid::Uuid::new_v4()),
                "expectedVersion": 0,
                "projectId": project,
                "graph": graph(specs),
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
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

pub async fn wait_terminal(h: &ToolHarness, id: &str) -> Value {
    for _ in 0..400 {
        let workflow = h.api.get(&format!("/api/workflows/{id}")).await;
        if matches!(
            workflow["state"].as_str(),
            Some("completed" | "failed" | "unknown")
        ) {
            return workflow;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("workflow {id} did not finish");
}
