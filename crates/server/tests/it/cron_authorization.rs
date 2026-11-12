//! Cron authorization through the production API, with a recorded local provider.
//! Denials must leave both the schedule and its run receipts unchanged.
use crate::support::{self, spec_flow::Evidence, tool_llm::ToolHarness};
use reqwest::{Method, StatusCode};
use rushdino_agent::caller::{Caller, Turn};
use serde_json::{json, Value};

fn target(conversation: &str) -> Value {
    json!({"kind":"agent_turn", "message":"Scheduled check", "conversation_id":conversation})
}

fn job(conversation: &str) -> Value {
    json!({"name":"Scheduled check", "enabled":false,
        "schedule":{"kind":"every", "interval_seconds":3600}, "target":target(conversation)})
}

async fn project(h: &ToolHarness, name: &str) -> (String, String) {
    let (id, conversation) = h.create_project(name).await;
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message":"Initialize scheduled work",
        "projectId":id, "conversationId":"desktop"}),
        )
        .await;
    let run_id = run["id"].as_str().expect("Project run");
    let waited = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(waited["state"], "completed", "{waited}");
    // Main synthesizes the Project result after its run becomes terminal.
    h.message_in("desktop", &format!("project-result-{run_id}"))
        .await;
    (id, conversation)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_project_caller_cannot_mutate_another_projects_agent_turn_schedule() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.knowledge_graph.enabled = false).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Ready".into());
    let (a, conversation_a) = project(&h, "Cron A").await;
    let (_, conversation_b) = project(&h, "Cron B").await;
    let token = support::caller_token(
        &h.state,
        Caller {
            actor: "bronto".into(),
            project: Some(a),
            ..Default::default()
        },
    );
    let own = h.api.post("/api/cron", job(&conversation_a)).await;
    let other = h.api.post("/api/cron", job(&conversation_b)).await;
    let own_path = format!("/api/cron/{}", own["id"].as_str().expect("own job"));
    let other_path = format!("/api/cron/{}", other["id"].as_str().expect("other job"));
    let (status, body) = h
        .api
        .call(Method::POST, &format!("{other_path}/run"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "operator run: {body}");
    // ADR 0063 deliberately admits broad non-Task cron reads, but not control.
    let (status, list) = h
        .api
        .call_as(token.secret(), Method::GET, "/api/cron", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == other["id"]));
    let (status, detail) = h
        .api
        .call_as(token.secret(), Method::GET, &other_path, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["runs"].as_array().unwrap().len(), 1);
    let (status, runs) = h
        .api
        .call_as(
            token.secret(),
            Method::GET,
            &format!("{other_path}/runs"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{runs}");
    assert_eq!(runs["items"], detail["runs"]);
    let before = h.api.get(&other_path).await;
    assert_eq!(before["runs"].as_array().unwrap().len(), 1);
    assert_eq!(detail, before);
    let own_before = h.api.get(&own_path).await;
    let list_before = h.api.get("/api/cron").await;
    let provider_calls = h.requests.lock().unwrap().len();
    let mut evidence = Evidence(Vec::new());
    for (method, path, payload) in [
        (Method::POST, "/api/cron".to_owned(), job(&conversation_b)),
        (
            Method::PATCH,
            own_path.clone(),
            json!({"target":target(&conversation_b)}),
        ),
        (
            Method::PATCH,
            other_path.clone(),
            json!({"name":"Taken over", "target":target(&conversation_a)}),
        ),
        (Method::POST, format!("{other_path}/pause"), Value::Null),
        (Method::POST, format!("{other_path}/resume"), Value::Null),
        (Method::POST, format!("{other_path}/run"), Value::Null),
        (Method::DELETE, other_path.clone(), Value::Null),
    ] {
        let (status, body) = h
            .api
            .call_as(token.secret(), method.clone(), &path, payload)
            .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{method} {path}: {status} {body}"
        );
        assert!(body.to_string().contains("cannot act on Project"), "{body}");
        assert_eq!(
            h.api.get(&other_path).await,
            before,
            "other job changed after {method} {path}"
        );
        assert_eq!(
            h.api.get(&own_path).await,
            own_before,
            "own job changed after {method} {path}"
        );
        assert_eq!(
            h.api.get("/api/cron").await,
            list_before,
            "job list changed after {method} {path}"
        );
        assert_eq!(h.requests.lock().unwrap().len(), provider_calls);
        evidence.record(
            "denied_without_changes",
            json!({"method":method.as_str(), "path":path, "status":status.as_u16(), "body":body}),
        );
    }
    let (status, _) = h
        .api
        .call_as(
            token.secret(),
            Method::POST,
            &format!("{own_path}/resume"),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "own Project control");
    evidence.record("unchanged_other_job_and_receipt", before);
    evidence.write(
        "cron_authorization_denials",
        "cron_authorization::a_project_caller_cannot_mutate_another_projects_agent_turn_schedule",
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn own_project_operator_and_main_keep_cron_control() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.knowledge_graph.enabled = false).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Ready".into());
    let (a, conversation) = project(&h, "Cron controls").await;
    let mut evidence = Evidence(Vec::new());
    for caller in [
        Some(Caller {
            actor: "bronto".into(),
            project: Some(a.clone()),
            ..Default::default()
        }),
        Some(Caller {
            actor: "main".into(),
            project: Some(a.clone()),
            turn: Turn::Main,
            ..Default::default()
        }),
        Some(Caller {
            actor: "main".into(),
            turn: Turn::Main,
            ..Default::default()
        }),
        None,
    ] {
        let token = caller
            .clone()
            .map(|caller| support::caller_token(&h.state, caller));
        let call = |method, path: String, body: Value| {
            let token = token.as_ref();
            let api = &h.api;
            async move {
                match token {
                    Some(token) => api.call_as(token.secret(), method, &path, body).await,
                    None => api.call(method, &path, Some(body)).await,
                }
            }
        };
        let (status, created) = call(Method::POST, "/api/cron".into(), job(&conversation)).await;
        assert_eq!(status, StatusCode::OK, "create {caller:?}: {created}");
        let path = format!("/api/cron/{}", created["id"].as_str().expect("created job"));
        for (method, suffix, body) in [
            (
                Method::PATCH,
                "",
                json!({"name":"Updated check", "target":target(&conversation)}),
            ),
            (Method::POST, "/resume", Value::Null),
            (Method::POST, "/pause", Value::Null),
            (Method::POST, "/run", Value::Null),
        ] {
            let (status, body) = call(method, format!("{path}{suffix}"), body).await;
            assert_eq!(status, StatusCode::OK, "{caller:?} {suffix}: {body}");
        }
        let detail = h.api.get(&path).await;
        assert_eq!(detail["job"]["name"], "Updated check");
        assert_eq!(detail["runs"].as_array().unwrap().len(), 1);
        assert_eq!(detail["runs"][0]["status"], "ok", "{detail}");
        let (status, deleted) = call(Method::DELETE, path.clone(), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{deleted}");
        assert_eq!(deleted["deleted"], true);
        assert_eq!(
            h.api.call(Method::GET, &path, None).await.0,
            StatusCode::NOT_FOUND
        );
        evidence.record(
            "authorized_lifecycle",
            json!({"caller":caller, "detail":detail, "deleted":deleted}),
        );
    }
    evidence.write(
        "cron_authorization_controls",
        "cron_authorization::own_project_operator_and_main_keep_cron_control",
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_callers_cannot_escape_through_general_or_unallocated_targets() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.knowledge_graph.enabled = false).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Ready".into());
    let (a, conversation) = project(&h, "Cron general targets").await;
    let own = h.api.post("/api/cron", job(&conversation)).await;
    let path = format!("/api/cron/{}", own["id"].as_str().expect("own job"));
    for turn in [Turn::Agent, Turn::Main] {
        let token = support::caller_token(
            &h.state,
            Caller {
                actor: if turn == Turn::Main { "main" } else { "bronto" }.into(),
                turn,
                project: Some(a.clone()),
                ..Default::default()
            },
        );
        for target in [
            json!({"kind":"agent_turn", "message":"General check"}),
            target("not-yet-allocated"),
        ] {
            let mut payload = job(&conversation);
            payload["target"] = target.clone();
            let general = h.api.post("/api/cron", payload.clone()).await;
            let general_path =
                format!("/api/cron/{}", general["id"].as_str().expect("general job"));
            let before = h.api.get("/api/cron").await;
            let detail_before = h.api.get(&general_path).await;
            for (method, route, body) in [
                (Method::POST, "/api/cron".to_owned(), payload),
                (Method::PATCH, path.clone(), json!({"target":target})),
                (
                    Method::PATCH,
                    general_path.clone(),
                    json!({"target":self::target(&conversation)}),
                ),
                (Method::POST, format!("{general_path}/pause"), Value::Null),
                (Method::POST, format!("{general_path}/resume"), Value::Null),
                (Method::POST, format!("{general_path}/run"), Value::Null),
                (Method::DELETE, general_path.clone(), Value::Null),
            ] {
                let (status, body) = h.api.call_as(token.secret(), method, &route, body).await;
                assert_eq!(status, StatusCode::BAD_REQUEST, "{turn:?} {route}: {body}");
                assert!(body.to_string().contains("outside it"), "{body}");
                assert_eq!(h.api.get("/api/cron").await, before);
                assert_eq!(h.api.get(&general_path).await, detail_before);
            }
        }
    }
    h.stop().await;
}
