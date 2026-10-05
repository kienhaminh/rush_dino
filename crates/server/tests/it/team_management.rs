//! HTTP chat → provider discovery → tool execution → disk reload → desktop API.
//! Failure cases: management not registered/discoverable, stale updates, invalid capability
//! accepted through the API, and a deleted member still visible after reload.
use crate::support::{self, signed::serve};
use axum::{extract::State, http::header, response::IntoResponse, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

type Evidence = Arc<Mutex<Vec<Value>>>;
async fn completion(
    State(evidence): State<Evidence>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let messages = body["messages"].as_array().unwrap();
    let (index, instruction) = messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, message)| {
            message["content"]
                .as_str()
                .filter(|text| message["role"] == "user" && text.starts_with("team-tool "))
                .map(|text| (index, text))
        })
        .unwrap();
    let (tool, args) = instruction
        .strip_prefix("team-tool ")
        .unwrap()
        .split_once(' ')
        .unwrap();
    let results: Vec<_> = messages[index + 1..]
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect();
    evidence.lock().unwrap().push(body.clone());
    let delta = if results.len() < 2 {
        let (name, arguments) = if results.is_empty() {
            ("tool_search", json!({"query":tool}).to_string())
        } else {
            (tool, args.to_owned())
        };
        json!({"tool_calls":[{"index":0,"id":format!("team-call-{}", uuid::Uuid::new_v4()),"type":"function","function":{"name":name,"arguments":arguments}}]})
    } else {
        json!({"content":"Team operation completed."})
    };
    let reason = if results.len() < 2 {
        "tool_calls"
    } else {
        "stop"
    };
    let chunk = json!({"id":"team","object":"chat.completion.chunk","choices":[{"index":0,"delta":delta,"finish_reason":null}]});
    let finish = json!({"id":"team","object":"chat.completion.chunk","choices":[{"index":0,"delta":{},"finish_reason":reason}]});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: {finish}\n\ndata: [DONE]\n\n"),
    )
}
async fn turn(base: &str, evidence: &Evidence, tool: &str, args: Value) -> Value {
    let response = reqwest::Client::new()
        .post(format!("{base}/api/chat"))
        .json(&json!({"message":format!("team-tool {tool} {args}")}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let reply: Value = response.json().await.unwrap();
    assert!(status.is_success(), "{reply}");
    assert_eq!(reply["status"], "completed", "{reply}");
    let requests = evidence.lock().unwrap();
    let last = requests.last().unwrap();
    let result = last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "tool")
        .unwrap();
    serde_json::from_str(result["content"].as_str().unwrap())
        .expect("operation returns JSON, not an execution error")
}
#[tokio::test]
async fn main_discovers_manages_and_deletes_a_teammate_through_chat() {
    let evidence: Evidence = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(completion))
            .with_state(evidence.clone()),
    )
    .await;
    let home = tempfile::tempdir().unwrap();
    let profile = ProviderProfile {
        id: "team-management".into(),
        name: "team-management".into(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "team-management".into(),
        base_url: Some(mock),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        profile.id.clone(),
        profile.default_model.clone(),
    ));
    config.profiles = vec![profile];
    let (app, state) =
        support::build_test_app_with_state(home.path(), config, CredentialsConfig::default()).await;
    let base = serve(app).await;
    let created = turn(&base,&evidence,"spawn_agents",json!({"name":"pocket-rex","description":"Inspect local code","system_prompt":"Inspect changes carefully.","tools":"read, agent_inbox","inbox_enabled":false,"temperament":"diligent"})).await;
    assert_eq!(created["status"], "created");
    let listing = turn(&base, &evidence, "agent_team", json!({"action":"list"})).await;
    assert!(listing["agents"]
        .as_array()
        .unwrap()
        .iter()
        .any(|agent| agent["name"] == "pocket-rex"));
    assert!(listing["available_tools"]
        .as_array()
        .unwrap()
        .contains(&json!("read")));
    let updated = turn(&base,&evidence,"agent_team",json!({"action":"update","name":"pocket-rex","description":"Review changes","tools":"read, grep, agent_inbox"})).await;
    assert_eq!(
        updated["agent"]["system_prompt"],
        "Inspect changes carefully."
    );
    assert_eq!(updated["agent"]["inbox_enabled"], false);
    let detail = turn(
        &base,
        &evidence,
        "agent_team",
        json!({"action":"get","name":"pocket-rex"}),
    )
    .await;
    assert_eq!(detail["agent"]["description"], "Review changes");
    let cron = state
        .engine()
        .unwrap()
        .tool_registry
        .get("cron_manage")
        .unwrap();
    let job: Value = serde_json::from_str(&cron.execute(json!({
        "action":"create", "name":"Scheduled team message", "enabled":false,
        "schedule":{"kind":"every","interval_seconds":3600},
        "target":{"kind":"agent_turn", "message":format!("team-tool agent_inbox {}", json!({"action":"send","to":"pocket-rex","content":"scheduled hello"}))}
    })).await.unwrap()).unwrap();
    cron.execute(json!({"action":"run_now", "jobId":job["id"]}))
        .await
        .unwrap();
    let scheduled_sender: String = sqlx::query_scalar(
        "SELECT from_agent FROM agent_messages WHERE to_agent = ? AND content = ?",
    )
    .bind("pocket-rex")
    .bind("scheduled hello")
    .fetch_one(state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(scheduled_sender, "main");
    let client = reqwest::Client::new();
    let invalid = client
        .post(format!("{base}/api/agents"))
        .json(&json!({"name":"bad-rex","description":"invalid","tools":"missing-tool"}))
        .send()
        .await
        .unwrap();
    assert!(invalid.status().is_client_error());
    assert!(!home.path().join("agents/bad-rex.md").exists());
    let runtime: Value = client
        .get(format!("{base}/api/agents/pocket-rex/runtime"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools: Vec<_> = runtime["toolSections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|section| section["tools"].as_array().unwrap())
        .collect();
    for name in [
        "read",
        "grep",
        "agent_inbox",
        "delegate",
        "message",
        "tool_search",
    ] {
        assert!(
            tools
                .iter()
                .any(|tool| tool["id"] == name && tool["enabled"] == true),
            "missing effective tool {name}: {runtime}"
        );
    }
    assert!(!tools
        .iter()
        .any(|tool| tool["id"] == "agent_team" && tool["enabled"] == true));
    {
        let requests = evidence.lock().unwrap();
        let management = requests
            .iter()
            .flat_map(|request| request["tools"].as_array().unwrap())
            .find(|tool| tool["function"]["name"] == "agent_team")
            .unwrap();
        assert_eq!(
            management["function"]["parameters"]["oneOf"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
    }
    let deleted = turn(
        &base,
        &evidence,
        "agent_delete",
        json!({"name":"pocket-rex"}),
    )
    .await;
    assert_eq!(deleted["status"], "deleted");
    assert!(!home.path().join("agents/pocket-rex.md").exists());
    let final_list: Value = client
        .get(format!("{base}/api/agents"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!final_list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|agent| agent["id"] == "pocket-rex"));
    let artifact = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist/team-management-e2e.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(artifact,serde_json::to_string_pretty(&json!({"created":created,"updated":updated,"runtime":runtime,"deleted":deleted,"invalidCapabilitiesRejected":true,"scheduledSender":scheduled_sender,"finalList":final_list,"providerRequests":evidence.lock().unwrap().len()})).unwrap()).unwrap();
}
