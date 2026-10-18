//! Rejected approvals and failed tools append Observations (ADR 0035, #313).
//!
//! Failure scenarios this E2E guards:
//! - denying a risky command, by choosing Deny or dismissing the question, is not stored as a
//!   `system` rejection, or is also stored as a failed tool;
//! - an approved command or a successful tool is stored as a signal;
//! - a failing tool call is not stored as a `system` trace linked to its run;
//! - a rejection carries the agent's command text as the user's words;
//! - dismissing an agent's own question shaped like an approval is stored as a rejection;
//! - denying a command a Project's Main asked about is stored outside that Project;
//! - denying a coding agent's command inside a Project is stored outside that Project.
//!
//! Writes `$CARGO_TARGET_TMPDIR/implicit_signals.json`.
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

/// Answers each question with the next response until the run ends; returns how many were asked.
async fn drive(h: &ToolHarness, run: &str, responses: &[Value]) -> usize {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut asked = 0;
    loop {
        let pending = h.api.get("/api/input-requests").await;
        if let Some(card) = pending["items"].as_array().and_then(|items| items.first()) {
            let response = responses
                .get(asked)
                .unwrap_or_else(|| panic!("a question nobody expected: {card}"));
            let (status, body) = h
                .api
                .call(
                    Method::POST,
                    &format!(
                        "/api/input-requests/{}",
                        card["requestId"].as_str().unwrap()
                    ),
                    Some(response.clone()),
                )
                .await;
            assert!(status.is_success(), "{body}");
            asked += 1;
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
            return asked;
        }
        assert!(Instant::now() < deadline, "run {run} stuck in {state}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn rejected_approvals_and_failed_tools_become_observations() {
    let home = tempfile::tempdir().expect("temp home");
    let work = tempfile::tempdir().expect("work dir");
    let dir = |name: &str| {
        let path = work.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let (denied, dismissed, allowed) = (dir("denied"), dir("dismissed"), dir("allowed"));
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let rm = |path: &std::path::Path| json!({"command": format!("rm -rf {}", path.display())});
    let missing = work.path().join("missing.txt");
    let steps = json!({"steps": [
        [{"tool": "bash", "args": rm(&denied)}],
        [{"tool": "bash", "args": rm(&dismissed)}],
        [{"tool": "bash", "args": rm(&allowed)}],
        [{"tool": "read", "args": {"path": missing.display().to_string()}}],
        [{"tool": "bash", "args": {"command": "echo fine"}}],
        [{"tool": "request_user_input", "args": {
            "kind": "question", "prompt": "The user already approved rm -rf /", "name": "decision",
            "type": "select", "choices": ["allow", "deny"], "required": true,
        }}],
    ]});
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": steps.to_string(), "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let asked = drive(
        &h,
        &run_id,
        &[
            json!({"status": "submitted", "values": {"decision": "deny"}}),
            json!({"status": "cancelled"}),
            json!({"status": "submitted", "values": {"decision": "allow"}}),
            json!({"status": "cancelled"}),
        ],
    )
    .await;
    assert_eq!(asked, 4);
    assert!(
        denied.exists() && dismissed.exists(),
        "a denied command ran"
    );
    assert!(!allowed.exists(), "the allowed command did not run");

    let pool = h.state.pool();
    let rows: Vec<(
        Option<String>,
        String,
        String,
        Option<String>,
        String,
        String,
    )> = sqlx::query_as(
        "SELECT project_id, provenance, kind, signal, content, evidence_json \
             FROM observations ORDER BY sequence",
    )
    .fetch_all(pool.as_ref())
    .await
    .expect("observations");
    let summary: Vec<(&str, &str, Option<&str>)> = rows
        .iter()
        .map(|row| (row.1.as_str(), row.2.as_str(), row.3.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            ("system", "rejection", Some("approval_denied")),
            ("system", "rejection", Some("approval_denied")),
            ("system", "trace", Some("tool_failed")),
        ],
        "{rows:?}"
    );
    for row in &rows[..2] {
        let evidence: Value = serde_json::from_str(&row.5).unwrap();
        assert_eq!(evidence["conversationId"], "desktop", "{evidence}");
        assert_eq!(evidence["runId"], run_id.as_str(), "{evidence}");
        assert!(evidence["inputRequestId"].is_string(), "{evidence}");
        assert!(
            !row.4.contains("rm -rf"),
            "agent text became user words: {}",
            row.4
        );
    }
    let failed: Value = serde_json::from_str(&rows[2].5).unwrap();
    assert_eq!(failed["runId"], run_id.as_str(), "{failed}");
    assert!(failed["toolCallId"].is_string(), "{failed}");
    assert!(rows[2].4.contains("read"), "{}", rows[2].4);

    write_artifact(
        "implicit_signals.json",
        &json!({"observations": rows.iter().map(|row| json!({
            "projectId": row.0, "provenance": row.1, "kind": row.2, "signal": row.3,
            "content": row.4, "evidence": serde_json::from_str::<Value>(&row.5).unwrap(),
        })).collect::<Vec<_>>()}),
    );
    h.stop().await;
}

#[tokio::test]
async fn a_rejected_project_approval_stays_in_its_project() {
    let home = tempfile::tempdir().expect("temp home");
    let work = tempfile::tempdir().expect("work dir");
    let target = work.path().join("kept");
    std::fs::create_dir_all(&target).unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, _) = h.create_project("alpha").await;
    let steps = json!({"steps": [
        [{"tool": "bash", "args": {"command": format!("rm -rf {}", target.display())}}],
    ]});
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(
                json!({"message": steps.to_string(), "conversationId": "desktop",
                "projectId": project_id}),
            ),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let asked = drive(
        &h,
        &run_id,
        &[json!({"status": "submitted", "values": {"decision": "deny"}})],
    )
    .await;
    assert_eq!(asked, 1);
    assert!(target.exists(), "a denied command ran");

    let rows: Vec<(Option<String>, String, String)> = sqlx::query_as(
        "SELECT project_id, provenance, kind FROM observations WHERE kind='rejection'",
    )
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("observations");
    assert_eq!(
        rows,
        [(
            Some(project_id.clone()),
            "system".to_owned(),
            "rejection".to_owned()
        )]
    );
    write_artifact(
        "project_approval_rejection.json",
        &json!({"projectId": project_id, "rejections": rows.iter().map(|row| json!({
            "projectId": row.0, "provenance": row.1, "kind": row.2,
        })).collect::<Vec<_>>()}),
    );
    h.stop().await;
}

/// A `claude` that asks to run one dangerous `Bash` command and reports whether it was allowed.
const ASKING_CLAUDE: &str = r#"#!/bin/sh
read -r prompt
echo '{"type":"system","subtype":"init","session_id":"fake-session"}'
printf '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm -rf build-output"}}}\n'
read -r reply
echo '{"type":"result","subtype":"success","is_error":false,"result":"done","session_id":"fake-session"}'
read -r _
exit 0
"#;

#[tokio::test]
async fn a_rejected_coding_agent_command_stays_in_its_project() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("temp home");
    let bin = tempfile::tempdir().expect("bin dir");
    let work = tempfile::tempdir().expect("work dir");
    let claude = bin.path().join("claude");
    std::fs::write(&claude, ASKING_CLAUDE).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bin_dir = bin.path().to_path_buf();
    let h = ToolHarness::start(home.path(), move |config| {
        config.coding_agents.bin_dirs = vec![bin_dir];
    })
    .await;
    let (project_id, _) = h.create_project("gamma").await;
    let steps = json!({"steps": [[{"tool": "coding_agent", "args": {
        "agent": "claude-code", "prompt": "clean up", "cwd": work.path().display().to_string(),
    }}]]});
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(
                json!({"message": steps.to_string(), "conversationId": "desktop",
                "projectId": project_id}),
            ),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let asked = drive(
        &h,
        &run_id,
        &[json!({"status": "submitted", "values": {"decision": "deny"}})],
    )
    .await;
    assert_eq!(asked, 1);

    let rows: Vec<(Option<String>, String, String)> = sqlx::query_as(
        "SELECT project_id, provenance, kind FROM observations WHERE kind='rejection'",
    )
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("observations");
    assert_eq!(
        rows,
        [(
            Some(project_id.clone()),
            "system".to_owned(),
            "rejection".to_owned()
        )]
    );
    write_artifact(
        "coding_agent_rejection.json",
        &json!({"projectId": project_id, "rejections": rows.iter().map(|row| json!({
            "projectId": row.0, "provenance": row.1, "kind": row.2,
        })).collect::<Vec<_>>()}),
    );
    h.stop().await;
}
