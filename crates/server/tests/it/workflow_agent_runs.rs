//! `agent.run` sessions (ADR 0056) driven by the recorded LLM through the agent domain function.
//!
//! Failure modes this guards:
//! - the agent's `write` or `bash` lands a file outside its workspace;
//! - a write inside the workspace is lost or missing from `changedFiles`;
//! - the session is offered `delegate`, `message` or `request_user_input`;
//! - the session's span is not a child of the node attempt;
//! - a session whose provider never answers outlives its timeout.
//!
//! Evidence is written to `$CARGO_TARGET_TMPDIR/workflow_agent_runs/`.
use std::{path::Path, time::Duration};

use rushdino_agent::{WorkflowAgentRequest, WorkflowAgentStatus};
use serde_json::{json, Value};
use sqlx::Row;

use crate::support::tool_llm::ToolHarness;

fn evidence(name: &str, value: &Value) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("workflow_agent_runs");
    std::fs::create_dir_all(&dir).expect("evidence dir");
    std::fs::write(
        dir.join(format!("{name}.json")),
        serde_json::to_string_pretty(value).unwrap(),
    )
    .expect("write evidence");
}

fn request<'a>(
    workflow: &'a str,
    call: &'a str,
    prompt: &'a str,
    workspace: &'a Path,
    provider: std::sync::Arc<rushdino_providers::Provider>,
    timeout: Duration,
) -> WorkflowAgentRequest<'a> {
    WorkflowAgentRequest {
        workflow_id: workflow,
        attempt_id: "attempt-agent-run",
        call_id: call,
        agent: None,
        prompt,
        workspace,
        project_id: None,
        environment: &[],
        chat: None,
        provider,
        model: "recorded".to_owned(),
        identity: Default::default(),
        timeout,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_run_writes_only_inside_its_workspace_and_is_traced_under_the_attempt() {
    let home = tempfile::tempdir().expect("home");
    let root = tempfile::tempdir().expect("workspace root");
    let workspace = root.path().join("project");
    std::fs::create_dir_all(&workspace).unwrap();
    let outside = root.path().join("outside.txt");
    // Outside every root the fence opens, temp directories included.
    let shell_root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("shell root");
    let shell_outside = shell_root.path().join("shell-outside.txt");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let engine = h.state.engine().expect("engine");
    let provider = engine
        .background_overrides("agent run")
        .await
        .provider
        .expect("recorded provider");
    let prompt = json!({"steps": [
        [{"tool": "write", "args": {"path": "src/proof.txt", "content": "agent-run-proof"}}],
        [{"tool": "write", "args": {"path": outside.display().to_string(), "content": "escaped"}}],
        [{"tool": "bash", "args": {"command": format!("echo escaped > {}", shell_outside.display())}}],
    ]})
    .to_string();
    h.llm
        .final_replies
        .lock()
        .unwrap()
        .insert(prompt.clone(), "Wrote src/proof.txt.".to_owned());

    let outcome = engine
        .run_workflow_agent(request(
            "workflow-agent-run",
            "call-confined",
            &prompt,
            &workspace,
            provider,
            Duration::from_secs(60),
        ))
        .await
        .expect("agent session");

    let session = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| body.to_string().contains("agent-run-proof"))
        .cloned()
        .collect::<Vec<_>>();
    let first = session.first().expect("agent session request");
    let mut tools: Vec<&str> = first["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    tools.sort_unstable();
    let last = session.last().expect("final agent request");
    let results: Vec<String> = last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str().map(str::to_owned))
        .collect();
    let pool = h.state.pool();
    let spans = crate::support::eventually(
        || async {
            sqlx::query(
                "SELECT kind,name,status,parent_span_id,trace_id FROM trace_spans \
                 WHERE workflow_id = 'workflow-agent-run' AND kind = 'agent_run'",
            )
            .fetch_all(pool.as_ref())
            .await
            .expect("agent spans")
        },
        |rows| {
            rows.first()
                .is_some_and(|row| row.get::<String, _>("status") != "running")
        },
    )
    .await;
    let span = spans.first().map(|row| {
        json!({
            "kind": row.get::<String, _>("kind"),
            "name": row.get::<String, _>("name"),
            "status": row.get::<String, _>("status"),
            "parent": row.get::<Option<String>, _>("parent_span_id"),
            "trace": row.get::<String, _>("trace_id"),
        })
    });
    evidence(
        "confined",
        &json!({
            "status": outcome.status.as_str(),
            "result": outcome.result,
            "changedFiles": outcome.changed_files,
            "tools": tools,
            "toolResults": results,
            "span": span,
        }),
    );

    assert_eq!(
        outcome.status,
        WorkflowAgentStatus::Succeeded,
        "{outcome:?}"
    );
    assert_eq!(outcome.agent, "ankylo");
    assert_eq!(outcome.result, "Wrote src/proof.txt.");
    assert_eq!(outcome.changed_files, ["src/proof.txt"]);
    assert_eq!(
        std::fs::read_to_string(workspace.join("src/proof.txt")).unwrap(),
        "agent-run-proof"
    );
    assert!(!outside.exists(), "write escaped the workspace");
    assert!(!shell_outside.exists(), "bash escaped the workspace");
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(
        results[1].contains("not under an allowed root"),
        "{results:?}"
    );
    assert_eq!(
        tools,
        [
            "bash",
            "edit",
            "glob",
            "grep",
            "read",
            "skill_load",
            "skill_search",
            "web_fetch",
            "web_search",
            "write"
        ]
    );
    let span = span.expect("agent_run span");
    assert_eq!(span["status"], "ok", "{span}");
    assert_eq!(span["parent"], "attempt-agent-run", "{span}");
    assert_eq!(span["trace"], "trace_workflow-agent-run", "{span}");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_run_stops_at_its_timeout() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let engine = h.state.engine().expect("engine");
    let provider = engine
        .background_overrides("agent run")
        .await
        .provider
        .expect("recorded provider");
    let _paused = h.llm.pause_request_containing("agent-run-never-answers");

    let started = std::time::Instant::now();
    let outcome = engine
        .run_workflow_agent(request(
            "workflow-agent-timeout",
            "call-timeout",
            "agent-run-never-answers",
            workspace.path(),
            provider,
            Duration::from_secs(1),
        ))
        .await
        .expect("agent session outcome");
    let elapsed = started.elapsed();
    let pool = h.state.pool();
    let status: Option<String> = crate::support::eventually(
        || async {
            sqlx::query_scalar(
                "SELECT status FROM trace_spans WHERE workflow_id = 'workflow-agent-timeout' \
                 AND kind = 'agent_run'",
            )
            .fetch_optional(pool.as_ref())
            .await
            .expect("agent span")
        },
        |status: &Option<String>| status.as_deref().is_some_and(|status| status != "running"),
    )
    .await;
    evidence(
        "timeout",
        &json!({
            "status": outcome.status.as_str(),
            "result": outcome.result,
            "elapsedMs": elapsed.as_millis() as u64,
            "spanStatus": status,
        }),
    );

    assert_eq!(outcome.status, WorkflowAgentStatus::TimedOut, "{outcome:?}");
    assert!(outcome.result.contains("timed out after 1 seconds"));
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
    assert_eq!(status.as_deref(), Some("error"));
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_run_is_reminded_of_its_workspace_checks_after_changing_code() {
    let home = tempfile::tempdir().expect("home");
    let root = tempfile::tempdir().expect("workspace root");
    let workspace = root.path().join("project");
    std::fs::create_dir_all(workspace.join(".git")).unwrap();
    std::fs::write(
        workspace.join("package.json"),
        r#"{"scripts": {"typecheck": "tsc --noEmit", "test": "vitest run"}}"#,
    )
    .unwrap();
    std::fs::write(workspace.join("pnpm-lock.yaml"), "").unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let engine = h.state.engine().expect("engine");
    let provider = engine
        .background_overrides("agent run")
        .await
        .provider
        .expect("recorded provider");
    let prompt = json!({"steps": [
        [{"tool": "write", "args": {"path": "src/agent-run-check.ts", "content": "export const y = 2;\n"}}],
        [{"tool": "bash", "args": {"command": "true"}}],
    ]})
    .to_string();

    let outcome = engine
        .run_workflow_agent(request(
            "workflow-agent-checks",
            "call-checks",
            &prompt,
            &workspace,
            provider,
            Duration::from_secs(60),
        ))
        .await
        .expect("agent session");

    let notes: Vec<Vec<String>> = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| body.to_string().contains("agent-run-check.ts"))
        .map(|body| {
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| crate::support::is_runtime_context(message))
                .map(crate::support::text_of)
                .filter(|text| text.contains("## Verify the change"))
                .collect()
        })
        .collect();
    evidence(
        "checks",
        &json!({"status": outcome.status.as_str(), "notes": notes}),
    );

    assert_eq!(
        outcome.status,
        WorkflowAgentStatus::Succeeded,
        "{outcome:?}"
    );
    // The first request, the one after the write, and the one after `bash`.
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes[0].is_empty(), "{notes:?}");
    assert_eq!(notes[1].len(), 1, "{notes:?}");
    assert!(notes[1][0].contains("- `pnpm run typecheck`"), "{notes:?}");
    assert!(notes[2].is_empty(), "{notes:?}");
    h.stop().await;
}
