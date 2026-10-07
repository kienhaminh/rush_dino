//! Background actions keep their prompts and results out of Main while exposing
//! durable run and session records.
//!
//! Failure modes covered:
//! - an empty prompt creates a run or session;
//! - a general action reuses Main's conversation or leaks Main context;
//! - Project actions share a session, use the wrong PM transcript, or publish
//!   their prompt/result into Main;
//! - generated Project artifacts land in the wrong Project;
//! - central operator input cannot find or resume a paused background run;
//! - a completed result is duplicated or lost after restart;
//! - a failed Project run loses its failure receipt or publishes it to Main;
//! - a general action starts without a known kind, so it has no fixed tool scope;
//! - a Project action takes a kind and quietly ignores it.

use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;

struct Evidence {
    events: Vec<Value>,
    file: &'static str,
}

impl Evidence {
    fn new(file: &'static str) -> Self {
        Self {
            events: Vec::new(),
            file,
        }
    }

    fn record(&mut self, case: &str, detail: Value) {
        self.events.push(json!({"case": case, "detail": detail}));
        write_artifact(
            self.file,
            &json!({
                "test": self.file,
                "model": "recorded OpenAI-compatible stream; no live inference",
                "runtimeHome": "disposable tempdir",
                "replay": "cargo test -p rushdino-server --test it background_actions:: -- --nocapture",
                "events": self.events,
            }),
        );
    }
}

fn string_field<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| panic!("{field} must be a nonempty string: {value}"))
}

async fn wait_for_run(h: &ToolHarness, id: &str) -> Value {
    h.api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await
}

async fn wait_for_input(h: &ToolHarness, run_id: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let questions = h.api.get("/api/input-requests").await;
            if let Some(input) = questions["items"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["runId"] == run_id).cloned())
            {
                return input;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("run input appears in the waiting questions")
}

async fn wait_for_output(h: &ToolHarness, conversation_id: &str, output: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let history = h
                .api
                .get(&format!("/api/conversations/{conversation_id}"))
                .await;
            if history["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["role"] == "assistant"
                        && message["content"]
                            .as_str()
                            .is_some_and(|content| content.contains(output))
                })
            }) {
                return history;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("background result published to its origin")
}

async fn wait_for_trace(h: &ToolHarness, session_id: &str, trace_id: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let traces = h
                .api
                .get(&format!("/api/traces?conversationId={session_id}&limit=50"))
                .await;
            if let Some(root) = traces["items"].as_array().and_then(|items| {
                items
                    .iter()
                    .find(|item| item["traceId"] == trace_id)
                    .cloned()
            }) {
                return root;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Project run trace is attributed to its background session")
}

async fn submit_background(
    h: &ToolHarness,
    message: String,
    title: &str,
    project_id: Option<&str>,
) -> (StatusCode, Value) {
    let mut body = json!({"message": message, "title": title});
    match project_id {
        Some(project_id) => body["projectId"] = json!(project_id),
        None => body["kind"] = json!("machine_review"),
    }
    h.api
        .call(Method::POST, "/api/background-runs", Some(body))
        .await
}

fn spec_draft(slug: &str, title: &str) -> String {
    json!({
        "tool": "spec",
        "args": {
            "action": "draft",
            "slug": slug,
            "title": title,
            "content": format!("# {title}\n\n## Goal\nKeep action work in its Project.\n\n## Scope\nGenerate this Project's independent draft.\n\n## Acceptance criteria\n- AC-1: the draft belongs to this Project.\n\n## Open questions\nNone.\n")
        }
    })
    .to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn background_actions_are_isolated_scoped_and_durable() {
    let mut evidence = Evidence::new("background_actions_contract.json");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let invalid_before = h.api.get("/api/background-runs").await;
    let (status, invalid) = h
        .api
        .call(
            Method::POST,
            "/api/background-runs",
            Some(json!({"message": "  \n", "title": "Empty"})),
        )
        .await;
    evidence.record(
        "empty_message_refused",
        json!({"status": status.as_u16(), "body": invalid}),
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    assert_eq!(h.api.get("/api/background-runs").await, invalid_before);

    let main_marker = "MAIN_CONTEXT_MUST_NOT_ENTER_BACKGROUND";
    let main_prompt = format!("PM_CHECKPOINT_MULTI_TOOL {main_marker}");
    let (status, main_run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": main_prompt, "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{main_run}");
    let main_run_id = string_field(&main_run, "id").to_owned();
    let main_input = wait_for_input(&h, &main_run_id).await;
    let main_paused = h.api.get(&format!("/api/runs/{main_run_id}")).await;
    assert_eq!(
        main_paused["snapshot"]["state"], "awaiting_input",
        "{main_paused}"
    );
    let main_before_background = h.api.get("/api/conversations/desktop").await;

    let general_prompt = "BACKGROUND_GENERAL_ACTION_MARKER";
    let (status, general) =
        submit_background(&h, general_prompt.to_owned(), "General action", None).await;
    evidence.record(
        "general.accepted",
        json!({"status": status.as_u16(), "run": general}),
    );
    assert!(status.is_success(), "{general}");
    let general_id = string_field(&general, "id").to_owned();
    let general_session = string_field(&general, "sessionId").to_owned();
    assert_eq!(general["conversationId"], general_session);
    let general_done = wait_for_run(&h, &general_id).await;
    assert_eq!(general_done["state"], "completed", "{general_done}");
    let main_still_paused = h.api.get(&format!("/api/runs/{main_run_id}")).await;
    assert_eq!(
        main_still_paused["snapshot"]["state"], "awaiting_input",
        "background completion disturbed Main: {main_still_paused}"
    );
    let main_after_background = h.api.get("/api/conversations/desktop").await;
    assert_eq!(
        main_after_background["messages"], main_before_background["messages"],
        "background completion changed Main history while it was waiting"
    );
    let main_input_response = h
        .api
        .call(
            Method::POST,
            &format!(
                "/api/input-requests/{}",
                string_field(&main_input, "requestId")
            ),
            Some(json!({"status": "submitted", "values": {"answer": "Main input confirmed"}})),
        )
        .await;
    assert_eq!(
        main_input_response.0,
        StatusCode::OK,
        "{}",
        main_input_response.1
    );
    let main_finished = wait_for_run(&h, &main_run_id).await;
    assert_eq!(main_finished["state"], "completed", "{main_finished}");
    let main_before = h.api.get("/api/conversations/desktop").await;

    let projects = [
        ("Background Alpha", "background-alpha"),
        ("Background Beta", "background-beta"),
    ];
    let mut project_runs = Vec::new();
    for (name, slug) in projects {
        let project = h.api.post("/api/projects", json!({"name": name})).await;
        let project_id = string_field(&project, "id").to_owned();
        let pm_agent_id = string_field(&project, "pmAgentId").to_owned();
        let pm_session_id = string_field(&project, "pmSessionId").to_owned();
        assert_eq!(
            pm_agent_id, "rex",
            "Project must use the shared PM definition"
        );
        let prompt = spec_draft(slug, name);
        let (status, run) = submit_background(&h, prompt.clone(), name, Some(&project_id)).await;
        evidence.record(
            "project.accepted",
            json!({"projectId": project_id, "pmAgentId": pm_agent_id, "pmSessionId": pm_session_id, "status": status.as_u16(), "run": run}),
        );
        assert!(status.is_success(), "{run}");
        let run_id = string_field(&run, "id").to_owned();
        let session_id = string_field(&run, "sessionId").to_owned();
        assert_eq!(
            run["conversationId"], pm_session_id,
            "Project run must use its PM transcript: {run}"
        );
        let finished = wait_for_run(&h, &run_id).await;
        assert_eq!(finished["state"], "completed", "{finished}");
        let trace_id = string_field(&finished, "traceId");
        let trace = wait_for_trace(&h, &session_id, trace_id).await;
        assert_eq!(trace["conversationId"], session_id);
        let specs = h
            .api
            .get(&format!("/api/projects/{project_id}/specs"))
            .await;
        assert!(
            specs["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["slug"] == slug)),
            "the Spec draft must be created in {project_id}: {specs}"
        );
        project_runs.push(json!({
            "id": run_id,
            "projectId": project_id,
            "pmAgentId": pm_agent_id,
            "pmSessionId": pm_session_id,
            "sessionId": session_id,
            "prompt": prompt,
            "finished": finished,
            "trace": trace,
            "specs": specs,
        }));
    }

    let general_summary = h.api.get("/api/conversations").await;
    let general_conversation = general_summary["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == general_session))
        .unwrap_or_else(|| panic!("general background session missing: {general_summary}"));
    assert_eq!(general_conversation["kind"], "user");
    assert_eq!(general_conversation["source"], "background");
    assert!(general_conversation["projectId"].is_null());
    let general_output = string_field(&general_done, "outputText");
    let general_history = wait_for_output(&h, &general_session, general_output).await;
    let general_assistant_results = general_history["messages"]
        .as_array()
        .expect("general session history")
        .iter()
        .filter(|message| {
            message["role"] == "assistant"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content.contains(general_output))
        })
        .count();
    assert_eq!(
        general_assistant_results, 1,
        "general result must be recorded exactly once: {general_history}"
    );

    let all_conversations = h.api.get("/api/conversations").await;
    for run in &project_runs {
        let row = all_conversations["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == run["sessionId"]))
            .unwrap_or_else(|| panic!("Project background session missing: {all_conversations}"));
        assert_eq!(row["kind"], "user");
        assert_eq!(row["source"], "background");
        assert_eq!(row["projectId"], run["projectId"]);
        assert_ne!(run["sessionId"], general_session);
        assert_ne!(project_runs[0]["sessionId"], project_runs[1]["sessionId"]);

        let output = string_field(&run["finished"], "outputText");
        let session = wait_for_output(&h, run["sessionId"].as_str().unwrap(), output).await;
        let assistant_results = session["messages"]
            .as_array()
            .expect("Project background history")
            .iter()
            .filter(|message| {
                message["role"] == "assistant"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(output))
            })
            .count();
        assert_eq!(
            assistant_results, 1,
            "Project result must be published to its background origin exactly once: {session}"
        );
    }

    let runs = h.api.get("/api/background-runs").await;
    for id in std::iter::once(general_id.as_str())
        .chain(project_runs.iter().map(|run| run["id"].as_str().unwrap()))
    {
        assert!(
            runs["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == id)),
            "background run list omits {id}: {runs}"
        );
    }

    let main_after = h.api.get("/api/conversations/desktop").await;
    assert_eq!(
        main_after["messages"], main_before["messages"],
        "background action changed Main history"
    );
    let action_request = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .find(|request| request.to_string().contains(general_prompt))
        .cloned()
        .expect("recorded provider request for general action");
    assert!(
        !action_request.to_string().contains(main_marker),
        "background request received Main context: {action_request}"
    );
    evidence.record(
        "completed_and_isolated",
        json!({
            "mainWhileWaiting": {"run": main_paused, "stillPausedAfterBackground": main_still_paused, "input": main_input, "resolved": {"status": main_input_response.0.as_u16(), "body": main_input_response.1}},
            "general": {"run": general_done, "session": general_history, "providerRequest": action_request},
            "projects": project_runs,
            "backgroundRuns": runs,
            "mainBefore": main_before["messages"],
            "mainAfter": main_after["messages"],
        }),
    );

    h.stop().await;
    let reopened = ToolHarness::start(home.path(), |_| {}).await;
    let restored_runs = reopened.api.get("/api/background-runs").await;
    for (id, session_id, output) in std::iter::once((
        general_id,
        general_session,
        string_field(&general_done, "outputText").to_owned(),
    ))
    .chain(project_runs.iter().map(|run| {
        (
            run["id"].as_str().unwrap().to_owned(),
            run["sessionId"].as_str().unwrap().to_owned(),
            string_field(&run["finished"], "outputText").to_owned(),
        )
    })) {
        assert!(
            restored_runs["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == id)),
            "restart lost background run {id}: {restored_runs}"
        );
        let session = reopened
            .api
            .get(&format!("/api/conversations/{session_id}"))
            .await;
        let result_count = session["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| {
                message["role"] == "assistant"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(&output))
            })
            .count();
        assert_eq!(
            result_count, 1,
            "restart lost or duplicated background result {id}: {session}"
        );
    }
    let restored_main = reopened.api.get("/api/conversations/desktop").await;
    assert_eq!(restored_main["messages"], main_before["messages"]);
    evidence.record(
        "restart_preserves_sessions_without_duplicates",
        json!({"runs": restored_runs, "main": restored_main}),
    );
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_project_action_is_visible_to_operator_without_main_receipts() {
    let mut evidence = Evidence::new("background_actions_input.json");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let project = h
        .api
        .post("/api/projects", json!({"name": "Background input"}))
        .await;
    let project_id = string_field(&project, "id").to_owned();
    let pm_agent_id = string_field(&project, "pmAgentId").to_owned();
    let pm_session_id = string_field(&project, "pmSessionId").to_owned();
    assert_eq!(
        pm_agent_id, "rex",
        "Project must use the shared PM definition"
    );
    let main_before = h.api.get("/api/conversations/desktop").await;
    let marker = "PM_CHECKPOINT_MULTI_TOOL";
    let (status, run) = submit_background(
        &h,
        marker.to_owned(),
        "Wait for operator input",
        Some(&project_id),
    )
    .await;
    assert!(status.is_success(), "{run}");
    let run_id = string_field(&run, "id").to_owned();
    let session_id = string_field(&run, "sessionId").to_owned();
    assert_eq!(run["conversationId"], pm_session_id);

    let input = wait_for_input(&h, &run_id).await;
    evidence.record(
        "input_available_centrally",
        json!({"run": run, "input": input}),
    );
    assert_eq!(input["runId"], run_id);
    assert_eq!(input["payload"]["spec"]["title"], "Confirm the change");
    let paused = h.api.get(&format!("/api/runs/{run_id}")).await;
    assert_eq!(paused["snapshot"]["state"], "awaiting_input", "{paused}");

    let before_resolution = h.api.get("/api/conversations/desktop").await;
    assert_eq!(
        before_resolution["messages"], main_before["messages"],
        "paused action leaked prompt or acknowledgement to Main"
    );
    let questions = h.api.get("/api/input-requests").await;
    assert!(questions["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["requestId"] == input["requestId"]));
    let (resolve_status, resolved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{}", string_field(&input, "requestId")),
            Some(
                json!({"status": "submitted", "values": {"answer": "background input confirmed"}}),
            ),
        )
        .await;
    assert_eq!(resolve_status, StatusCode::OK, "{resolved}");
    let completed = wait_for_run(&h, &run_id).await;
    assert_eq!(completed["state"], "completed", "{completed}");

    let main_after = h.api.get("/api/conversations/desktop").await;
    assert_eq!(
        main_after["messages"], main_before["messages"],
        "completed action leaked prompt, acknowledgement or result to Main"
    );
    let output = string_field(&completed, "outputText");
    let bg_history = wait_for_output(&h, &session_id, output).await;
    let responses = bg_history["messages"]
        .as_array()
        .expect("background origin transcript")
        .iter()
        .filter(|message| {
            message["role"] == "assistant"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content.contains(output))
        })
        .count();
    assert_eq!(
        responses, 1,
        "resumed output must be published once to the background origin: {bg_history}"
    );
    evidence.record(
        "input_resolved_without_main_receipt",
        json!({"paused": paused, "resolved": resolved, "completed": completed, "backgroundHistory": bg_history, "main": main_after}),
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_project_action_publishes_one_background_failure_receipt() {
    let mut evidence = Evidence::new("background_actions_failure.json");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let project = h
        .api
        .post("/api/projects", json!({"name": "Background failure"}))
        .await;
    let project_id = string_field(&project, "id").to_owned();
    let pm_agent_id = string_field(&project, "pmAgentId").to_owned();
    let pm_session_id = string_field(&project, "pmSessionId").to_owned();
    assert_eq!(
        pm_agent_id, "rex",
        "Project must use the shared PM definition"
    );
    *h.llm.rate_limit_system_with.lock().unwrap() =
        Some("You are Rex, an indigo tyrannosaur".to_owned());
    let main_before = h.api.get("/api/conversations/desktop").await;

    let (status, run) = submit_background(
        &h,
        "A request that should fail at the Project model".to_owned(),
        "Failed Project action",
        Some(&project_id),
    )
    .await;
    assert!(status.is_success(), "{run}");
    let run_id = string_field(&run, "id").to_owned();
    let session_id = string_field(&run, "sessionId").to_owned();
    assert_eq!(run["conversationId"], pm_session_id);

    let failed = wait_for_run(&h, &run_id).await;
    evidence.record(
        "project_run_failed",
        json!({"run": run, "terminal": failed}),
    );
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|error| error.contains("429")),
        "failure should retain the provider error: {failed}"
    );

    let history = wait_for_output(&h, &session_id, "Project request failed:").await;
    let failure_receipts: Vec<_> = history["messages"]
        .as_array()
        .expect("background origin messages")
        .iter()
        .filter(|message| message["id"] == format!("project-result-{run_id}"))
        .collect();
    assert_eq!(failure_receipts.len(), 1, "{history}");
    assert_eq!(failure_receipts[0]["role"], "assistant");
    assert!(
        failure_receipts[0]["content"]
            .as_str()
            .is_some_and(
                |content| content.contains("Project request failed:") && content.contains("429")
            ),
        "the background origin should receive the failure reason: {history}"
    );

    let main_after = h.api.get("/api/conversations/desktop").await;
    assert_eq!(main_after["messages"], main_before["messages"]);
    evidence.record(
        "failure_receipt_stays_in_background_origin",
        json!({"backgroundHistory": history, "mainBefore": main_before["messages"], "mainAfter": main_after["messages"]}),
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn general_actions_need_a_known_kind_and_project_actions_take_none() {
    let mut evidence = Evidence::new("background_actions_kind.json");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let project = h
        .api
        .post("/api/projects", json!({"name": "Kind check"}))
        .await;
    let project_id = string_field(&project, "id").to_owned();
    let runs_before = h.api.get("/api/background-runs").await;
    let conversations_before = h.api.get("/api/conversations").await;

    let message = "Review the machine.";
    let refused = [
        ("missing_kind", json!({"message": message})),
        (
            "unknown_kind",
            json!({"message": message, "kind": "format_disk"}),
        ),
        ("empty_kind", json!({"message": message, "kind": ""})),
        (
            "kind_with_project",
            json!({"message": message, "kind": "machine_review", "projectId": project_id}),
        ),
    ];
    for (case, body) in refused {
        let (status, error) = h
            .api
            .call(Method::POST, "/api/background-runs", Some(body))
            .await;
        evidence.record(case, json!({"status": status.as_u16(), "body": error}));
        assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: {error}");
    }
    assert_eq!(h.api.get("/api/background-runs").await, runs_before);
    assert_eq!(
        h.api.get("/api/conversations").await,
        conversations_before,
        "a refused action left a session behind"
    );

    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/background-runs",
            Some(json!({"message": message, "kind": "disk_review"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let session = string_field(&run, "sessionId").to_owned();
    assert_eq!(
        wait_for_run(&h, string_field(&run, "id")).await["state"],
        "completed"
    );
    let kind: String = sqlx::query_scalar("SELECT background_kind FROM conversations WHERE id=?")
        .bind(&session)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("the session keeps its kind");
    assert_eq!(kind, "disk_review");
    evidence.record("accepted", json!({"run": run, "kind": kind}));
    h.stop().await;
}
