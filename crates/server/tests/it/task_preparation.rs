//! A Task started from an idea: Rex reads the named Library document, asks in
//! Needs you, proposes after the answers and Phase 1 starts only on approval.
//!
//! Evidence is written to `$CARGO_TARGET_TMPDIR/project_pm/task_preparation/evidence.json`.
use crate::support::{
    project_evidence::Evidence,
    signed::{OwnedServer, Signed},
};
use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

const SECRET: &str = "task-preparation-test-secret";

/// Records each preparation request and answers by its stage.
#[derive(Clone, Default)]
struct Mock {
    requests: Arc<Mutex<Vec<Value>>>,
    provider_requests: Arc<Mutex<Vec<Value>>>,
}

fn sse(content: &str) -> String {
    let chunk = json!({
        "id": "task-preparation-test",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]
    });
    let usage = json!({
        "id": "task-preparation-test",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 30, "total_tokens": 130}
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let contents: Vec<&str> = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["content"].as_str())
        .collect();
    if !contents.iter().any(|c| c.contains("TASK_PREPARATION")) {
        return sse("not a preparation");
    }
    mock.provider_requests.lock().unwrap().push(body.clone());
    let request = contents
        .iter()
        .rev()
        .find_map(|c| serde_json::from_str::<Value>(c).ok())
        .unwrap_or_default();
    mock.requests.lock().unwrap().push(request.clone());
    let reply = if request["stage"] == "clarify" {
        json!({"decision":"ask","title":"Release notes people actually read","questions":[
            {"prompt":"Who reads the release notes first?","options":["People upgrading","Contributors","Both"]},
            {"prompt":"Should breaking changes lead?","options":["Yes, first","Inline"]}
        ]})
    } else {
        json!({"decision":"propose","title":"Release notes people actually read",
            "request":"Rewrite the 0.9.2 notes for people upgrading.",
            "criteria":["Leads with the three changes that matter most","Every breaking change has a migration step"],
            "processId":null,"changes":"Narrowed to the 0.9.2 notes."})
    };
    sse(&reply.to_string())
}

async fn responses(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    mock.provider_requests.lock().unwrap().push(body);
    let reply = json!({"decision":"ask","title":"Prepare the release","questions":[
        {"prompt":"Who is the audience?","options":["Users","Contributors"]}
    ]});
    let delta = json!({"type":"response.output_text.delta","delta":reply.to_string()});
    let completed = json!({"type":"response.completed"});
    format!("data: {delta}\n\ndata: {completed}\n\n")
}

fn fixture_config(home: &Path, llm_base: &str) -> (AppConfig, CredentialsConfig) {
    let mut config =
        AppConfig::load_from_path(&home.join("config.toml")).expect("load temporary config");
    config.profiles = vec![ProviderProfile {
        id: "task-preparation-mock".to_owned(),
        name: "task-preparation-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{llm_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "task-preparation-mock".to_owned(),
        model: "gpt-4.1".to_owned(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "task-preparation-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("task-preparation-test-key".to_owned()),
            ..Default::default()
        },
    );
    (config, credentials)
}

async fn wait_for(api: &Signed, task_id: &str, until: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let task = api.get(&format!("/api/tasks/{task_id}")).await;
            if until(&task) {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Task {task_id} did not reach the expected state"))
}

async fn command(
    api: &Signed,
    task: &Value,
    id: &str,
    body: Value,
) -> (reqwest::StatusCode, Value) {
    let mut payload = json!({"commandId": id, "expectedVersion": task["version"]});
    payload
        .as_object_mut()
        .unwrap()
        .extend(body.as_object().cloned().unwrap_or_default());
    api.call(
        reqwest::Method::POST,
        &format!("/api/tasks/{}/commands", task["id"].as_str().unwrap()),
        Some(payload),
    )
    .await
}

#[tokio::test]
async fn preparation_uses_responses_without_temperature_for_gpt_6() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    init::ensure_rushdino_dir_at(home.path()).expect("initialize temporary runtime home");
    let mock = Mock::default();
    let mut llm_server = OwnedServer::start(
        Router::new()
            .route("/v1/responses", post(responses))
            .with_state(mock.clone()),
    )
    .await;
    let (mut config, credentials) = fixture_config(home.path(), &llm_server.base);
    config.chat_model_choice.as_mut().unwrap().model = "gpt-6.1-terra".into();
    let (app, state) =
        crate::support::build_test_app_with_state(home.path(), config, credentials).await;
    let mut app_server = OwnedServer::start(app).await;
    let api = Signed::new(app_server.base.clone(), SECRET);
    let workspace = home.path().join("project");
    std::fs::create_dir_all(&workspace).unwrap();
    let project = api
        .post(
            "/api/projects",
            json!({"name":"Release","path":workspace.to_string_lossy()}),
        )
        .await;
    let task = api
        .post(
            "/api/tasks/ideas",
            json!({"commandId":"idea","expectedVersion":0,"projectId":project["id"],"idea":"Prepare release notes"}),
        )
        .await;
    let asking = wait_for(&api, task["id"].as_str().unwrap(), |task| {
        task["preparation"]["state"] == "asking"
    })
    .await;
    assert_eq!(asking["title"], "Prepare the release");
    {
        let requests = mock.provider_requests.lock().unwrap();
        let request = requests
            .iter()
            .find(|request| {
                request["input"].as_array().is_some_and(|input| {
                    input.iter().any(|item| {
                        item["content"]
                            .as_str()
                            .is_some_and(|text| text.contains("TASK_PREPARATION"))
                    })
                })
            })
            .expect("preparation Responses request");
        assert_eq!(request["model"], "gpt-6.1-terra");
        assert!(request.get("temperature").is_none(), "{request}");
    }
    if let Some(engine) = state.engine_opt() {
        engine.stop_background_work().await;
    }
    app_server.stop().await;
    llm_server.stop().await;
}

#[tokio::test]
async fn an_idea_is_prepared_with_the_operator_before_phase_one() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    init::ensure_rushdino_dir_at(home.path()).expect("initialize temporary runtime home");
    let mock = Mock::default();
    let mut llm_server = OwnedServer::start(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(completions)))
            .with_state(mock.clone()),
    )
    .await;
    let (config, credentials) = fixture_config(home.path(), &llm_server.base);
    let (app, state) =
        crate::support::build_test_app_with_state(home.path(), config, credentials).await;
    let mut app_server = OwnedServer::start(app).await;
    let api = Signed::new(app_server.base.clone(), SECRET);
    let mut evidence = Evidence::new(
        "task_preparation",
        "task_preparation::an_idea_is_prepared_with_the_operator_before_phase_one",
    );

    let workspace = home.path().join("docs-project");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::write(
        workspace.join("CHANGELOG.md"),
        "# 0.9.2\n- Breaking: config keys renamed\n",
    )
    .unwrap();
    let project = api
        .post(
            "/api/projects",
            json!({"name":"Docs","path":workspace.to_string_lossy()}),
        )
        .await;
    let project_id = project["id"].as_str().unwrap();
    let documents = api
        .get(&format!("/api/projects/{project_id}/library/documents"))
        .await;
    let changelog = documents
        .as_array()
        .or_else(|| documents["items"].as_array())
        .into_iter()
        .flatten()
        .find(|d| d["path"] == "CHANGELOG.md")
        .cloned()
        .unwrap_or_else(|| panic!("CHANGELOG.md in the Library: {documents}"));

    let (status, refused) = api
        .call(
            reqwest::Method::POST,
            "/api/tasks/ideas",
            Some(json!({"commandId":"idea-bad","expectedVersion":0,"projectId":project_id,"idea":"   "})),
        )
        .await;
    assert_eq!(
        status,
        reqwest::StatusCode::UNPROCESSABLE_ENTITY,
        "{refused}"
    );

    let task = api
        .post(
            "/api/tasks/ideas",
            json!({"commandId":"idea","expectedVersion":0,"projectId":project_id,
                "idea":"Our release notes feel thin. Make them useful for people upgrading.",
                "context":[{"root":changelog["root"],"path":"CHANGELOG.md"}]}),
        )
        .await;
    assert_eq!(task["source"], "idea");
    assert_eq!(task["preparation"]["state"], "reading");
    evidence.record("idea_created", json!({"task": task}));

    let asking = wait_for(&api, task["id"].as_str().unwrap(), |t| {
        t["preparation"]["state"] == "asking"
    })
    .await;
    assert_eq!(asking["state"], "needs_attention", "{asking}");
    assert_eq!(asking["title"], "Release notes people actually read");
    assert_eq!(
        asking["preparation"]["questions"].as_array().unwrap().len(),
        2
    );
    assert!(asking["phases"].as_array().unwrap().is_empty());
    let clarify = mock.requests.lock().unwrap()[0].clone();
    assert!(
        clarify["context"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("config keys renamed")),
        "Rex reads the named document: {clarify}"
    );
    evidence.record("rex_asked", json!({"task": asking, "request": clarify}));

    let (status, early) = command(
        &api,
        &asking,
        "approve-early",
        json!({"action":"approve","proposal":{"title":"t","request":"r","criteria":["c"]}}),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT, "{early}");

    let (status, answered) = command(
        &api,
        &asking,
        "answer-q1",
        json!({"action":"answer","questionId":"q1","answer":"People upgrading"}),
    )
    .await;
    assert!(status.is_success(), "{answered}");
    assert_eq!(answered["state"], "needs_attention");
    let (status, skipped) = command(
        &api,
        &answered,
        "skip-q2",
        json!({"action":"answer","questionId":"q2","skip":true}),
    )
    .await;
    assert!(status.is_success(), "{skipped}");
    assert_eq!(skipped["preparation"]["state"], "proposing");

    let proposed = wait_for(&api, task["id"].as_str().unwrap(), |t| {
        t["preparation"]["state"] == "proposed"
    })
    .await;
    assert_eq!(proposed["state"], "needs_attention");
    assert_eq!(
        proposed["preparation"]["proposal"]["criteria"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let propose = mock.requests.lock().unwrap()[1].clone();
    assert_eq!(propose["questions"][0]["answer"], "People upgrading");
    assert_eq!(propose["questions"][1]["state"], "skipped");
    evidence.record(
        "rex_proposed",
        json!({"task": proposed, "request": propose}),
    );

    let mut edited = proposed["preparation"]["proposal"].clone();
    edited["criteria"]
        .as_array_mut()
        .unwrap()
        .push(json!("Links the full changelog"));
    let (status, started) = command(
        &api,
        &proposed,
        "approve",
        json!({"action":"approve","proposal":edited}),
    )
    .await;
    assert!(status.is_success(), "{started}");
    assert_eq!(started["preparation"]["state"], "approved");
    assert_eq!(started["criteria"].as_array().unwrap().len(), 3);
    assert_eq!(started["phases"].as_array().unwrap().len(), 1);
    let (status, replayed) = command(
        &api,
        &proposed,
        "approve",
        json!({"action":"approve","proposal":edited}),
    )
    .await;
    assert!(status.is_success(), "{replayed}");
    assert_eq!(replayed["preparation"]["state"], "approved");
    evidence.record("approved_and_started", json!({"task": started}));

    let phase_one = wait_for(&api, task["id"].as_str().unwrap(), |t| {
        t["state"] != "planning"
    })
    .await;
    assert_eq!(phase_one["preparation"]["state"], "approved");
    assert!(
        !phase_one["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("Rex"),
        "Phase 1 dispatch, not Preparation, settles the Task: {phase_one}"
    );
    evidence.record("phase_one_dispatched", json!({"task": phase_one}));

    assert_eq!(mock.requests.lock().unwrap().len(), 2, "one call per stage");
    for request in mock.provider_requests.lock().unwrap().iter() {
        assert!(request.get("temperature").is_none(), "{request}");
    }
    evidence.snapshot(state.pool().as_ref()).await;
    if let Some(engine) = state.engine_opt() {
        engine.stop_background_work().await;
    }
    app_server.stop().await;
    llm_server.stop().await;
}
