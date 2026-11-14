//! General background actions isolate Main, publish exactly once, and survive restart.
use crate::support::{server::write_artifact, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn background_actions_are_isolated_scoped_and_durable() {
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let invalid_before = h.api.get("/api/background-runs").await;
    let (status, invalid) = h
        .api
        .call(
            Method::POST,
            "/api/background-runs",
            Some(json!({"message":"  \n", "title":"Empty"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    assert_eq!(h.api.get("/api/background-runs").await, invalid_before);

    let main_marker = "MAIN_CONTEXT_MUST_NOT_ENTER_BACKGROUND";
    let main_run = h.api.post("/api/runs", json!({"message":format!("PM_CHECKPOINT_MULTI_TOOL {main_marker}"), "conversationId":"desktop"})).await;
    let main_run_id = string_field(&main_run, "id").to_owned();
    let main_input = wait_for_input(&h, &main_run_id).await;
    let main_paused = h.api.get(&format!("/api/runs/{main_run_id}")).await;
    assert_eq!(
        main_paused["snapshot"]["state"], "awaiting_input",
        "{main_paused}"
    );
    let main_before_background = h.api.get("/api/conversations/desktop").await;

    let general_prompt = "BACKGROUND_GENERAL_ACTION_MARKER";
    let (status, general) = h.api.call(Method::POST, "/api/background-runs",
        Some(json!({"message":general_prompt, "title":"General action", "kind":"machine_review"}))).await;
    assert!(status.is_success(), "{general}");
    let general_id = string_field(&general, "id").to_owned();
    let general_session = string_field(&general, "sessionId").to_owned();
    assert_eq!(general["conversationId"], general_session);
    assert_ne!(general_session, "desktop");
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
        "background completion changed waiting Main history"
    );
    let main_input_response = h
        .api
        .call(
            Method::POST,
            &format!(
                "/api/input-requests/{}",
                string_field(&main_input, "requestId")
            ),
            Some(json!({"status":"submitted", "values":{"approved":"Main input confirmed"}})),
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

    let conversations = h.api.get("/api/conversations").await;
    let row = conversations["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == general_session))
        .unwrap_or_else(|| panic!("background session missing: {conversations}"));
    assert_eq!(row["kind"], "user");
    assert_eq!(row["source"], "background");
    let output = string_field(&general_done, "outputText").to_owned();
    let history = wait_for_output(&h, &general_session, &output).await;
    assert_eq!(
        history["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| {
                message["role"] == "assistant"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(&output))
            })
            .count(),
        1,
        "result must be recorded exactly once: {history}"
    );
    let runs = h.api.get("/api/background-runs").await;
    assert!(
        runs["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["id"] == general_id),
        "{runs}"
    );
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
    write_artifact(
        "background_actions_contract.json",
        &json!({
            "mainWhileWaiting":{"before":main_paused,"after":main_still_paused},
            "general":{"run":general_done,"session":history,"providerRequest":action_request},
            "backgroundRuns":runs,"mainBefore":main_before,"mainAfter":main_after
        }),
    );
    h.stop().await;

    let reopened = ToolHarness::start(home.path(), |_| {}).await;
    let restored_runs = reopened.api.get("/api/background-runs").await;
    assert!(
        restored_runs["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["id"] == general_id),
        "restart lost background run: {restored_runs}"
    );
    let restored = reopened
        .api
        .get(&format!("/api/conversations/{general_session}"))
        .await;
    assert_eq!(
        restored["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| {
                message["role"] == "assistant"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(&output))
            })
            .count(),
        1,
        "restart lost or duplicated background result: {restored}"
    );
    let restored_main = reopened.api.get("/api/conversations/desktop").await;
    assert_eq!(restored_main["messages"], main_before["messages"]);
    write_artifact(
        "background_actions_restart.json",
        &json!({"runs":restored_runs,"session":restored,"main":restored_main}),
    );
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn general_actions_need_a_known_kind() {
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let runs_before = h.api.get("/api/background-runs").await;
    let conversations_before = h.api.get("/api/conversations").await;
    let message = "Review the machine.";
    let mut refusals = Vec::new();
    for body in [
        json!({"message":message}),
        json!({"message":message,"kind":"format_disk"}),
        json!({"message":message,"kind":""}),
    ] {
        let (status, error) = h
            .api
            .call(Method::POST, "/api/background-runs", Some(body))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        refusals.push(error);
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
            Some(json!({"message":message,"kind":"disk_review"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let session = string_field(&run, "sessionId");
    assert_eq!(
        wait_for_run(&h, string_field(&run, "id")).await["state"],
        "completed"
    );
    let kind: String = sqlx::query_scalar("SELECT background_kind FROM conversations WHERE id=?")
        .bind(session)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("session keeps its kind");
    assert_eq!(kind, "disk_review");
    write_artifact(
        "background_actions_kind.json",
        &json!({"refusals":refusals,"accepted":run,"kind":kind}),
    );
    h.stop().await;
}
