//! Main offers the expected workspace tools and leaves stored Memory on demand.
use crate::support;
use crate::support::signed::serve;

use std::sync::{Arc, Mutex};

use axum::{extract::State, http::header, response::IntoResponse, routing::post, Json, Router};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

type Captured = Arc<Mutex<Vec<Value>>>;

async fn reply(State(captured): State<Captured>, Json(body): Json<Value>) -> impl IntoResponse {
    captured.lock().unwrap().push(body);
    let chunk = json!({"id": "basic", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
}

fn tool_names(request: &Value) -> Vec<String> {
    let mut names: Vec<String> = request["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

fn system_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn main_turns_send_the_basic_tools() {
    let captured: Captured = Arc::default();
    let mock = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(reply)))
            .with_state(captured.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "basic-mock".to_owned(),
        name: "basic-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![profile];
    config.chat_model_choice = Some(support::chat_on("basic-mock", "basic-model"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "basic-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    // Import a matching record at startup.
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The price page lists every plan in euros. PRIVATE_TAIL_MARKER\n",
    )
    .unwrap();
    let app = support::build_test_app(home.path(), config, credentials).await;
    assert!(home.path().join("MEMORY.md.imported").exists());
    let base = serve(app).await;
    let client = reqwest::Client::new();

    let turn = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "Tạo nhiệm vụ viết trang giá trong tài liệu “price page”."}))
        .send()
        .await
        .expect("chat");
    assert!(turn.status().is_success(), "{}", turn.text().await.unwrap());

    let request = captured
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("provider request");
    let names = tool_names(&request);
    assert_eq!(
        names,
        ["bash", "memory", "read", "send_user", "tool_search"]
    );
    let description = |name: &str| {
        let tool = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["function"]["name"] == name)
            .unwrap();
        tool["function"]["description"].as_str().unwrap()
    };
    let search = description("tool_search");
    assert!(search.contains("exact name") && !search.contains("English"));
    let bash = description("bash");
    assert!(bash.contains("Never run coding CLIs") && bash.contains("through scripts"));
    assert!(bash.contains("target=client") && bash.contains("approval"));
    let system = system_text(&request);
    assert!(!system.contains("target=client"), "{system}");
    assert!(
        system.contains("Reply in the user's language")
            && system.contains("Use English for internal work")
    );
    assert!(
        !system.contains("Tool name index") && !system.contains("operator-only"),
        "the tool schemas list the tools and the server refuses operator-only actions: {system}"
    );
    assert!(!system.contains("Use tool_search"), "{system}");

    // Even a matching memory stays out of the request until explicitly searched.
    assert!(
        !system.contains("PRIVATE_TAIL_MARKER"),
        "Memory was imported: {system}"
    );
    let messages = request["messages"].as_array().unwrap();
    let text = |message: &Value| message["content"].as_str().unwrap_or_default().to_owned();
    let last = messages.last().unwrap();
    assert!(
        text(last).contains("Tạo nhiệm vụ viết trang giá trong tài liệu “price page”."),
        "the user's message stays last: {last}"
    );
    let sent = messages.iter().map(text).collect::<Vec<_>>().join("\n");
    assert!(!sent.contains("## Recall hint"));
    assert!(!sent.contains("The price page lists every plan in euros."));
    assert!(!sent.contains("PRIVATE_TAIL_MARKER"));
    assert!(system.contains("You are Dino."));
    assert!(!system.contains("## Peer Bots"));
}

#[tokio::test]
async fn discovery_lists_only_permitted_names_and_appends_schemas_once() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |config| {
        config.capabilities.disabled_tools = vec!["browser".into()];
    })
    .await;
    let results = h
        .steps(
            "desktop",
            vec![
                vec![("tool_search", json!({"query":"*"}))],
                vec![("tool_search", json!({"query":"team_tasks"}))],
                vec![("tool_search", json!({"query":"team_tasks, space"}))],
                vec![("tool_search", json!({"query":"write, edit, glob"}))],
                vec![("tool_search", json!({"query":"grep, background_process"}))],
            ],
        )
        .await;
    let listing: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
    let available = listing["available"].as_array().unwrap();
    for name in [
        "team_tasks",
        "space",
        "skill_search",
        "skill_load",
        "write",
        "edit",
        "glob",
        "grep",
        "background_process",
    ] {
        assert!(available.contains(&json!(name)), "{listing}");
    }
    for name in ["browser", "channel_history", "tool_search"] {
        assert!(!available.contains(&json!(name)), "{listing}");
    }
    let requests = h.requests.lock().unwrap();
    let menus: Vec<_> = requests
        .iter()
        .filter_map(|r| r["tools"].as_array())
        .collect();
    assert_eq!(menus.len(), 6);
    assert_eq!(menus[0], menus[1]);
    for (step, name) in [(2, "team_tasks"), (3, "space")] {
        let menu = menus[step];
        assert!(menu.starts_with(menus[step - 1]));
        assert_eq!(menu.len(), menus[step - 1].len() + 1);
        assert_eq!(menu.last().unwrap()["function"]["name"], name);
    }
    for (step, expected) in [
        (4, vec!["write", "edit", "glob"]),
        (5, vec!["grep", "background_process"]),
    ] {
        assert!(menus[step].starts_with(menus[step - 1]));
        let added = &menus[step][menus[step - 1].len()..];
        assert_eq!(
            added
                .iter()
                .map(|tool| tool["function"]["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[tokio::test]
async fn discovery_abstains_before_loading_an_explicit_choice_and_traces_misses() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |config| {
        config.capabilities.disabled_tools = vec!["manage_bots".into()];
    })
    .await;
    let results = h
        .steps(
            "desktop",
            vec![
                vec![("tool_search", json!({"query":"manage_bots"}))],
                vec![("tool_search", json!({"query":"web"}))],
                vec![("tool_search", json!({"query":"web_fetch"}))],
                vec![("tool_search", json!({"query":"create image"}))],
            ],
        )
        .await;
    let value =
        |i: usize| serde_json::from_str::<Value>(results[i]["content"].as_str().unwrap()).unwrap();
    assert_eq!(value(0)["loaded"], json!([]));
    assert!(!value(0)["hint"].as_str().unwrap().contains("English"));
    let choices = value(1);
    let candidates = choices["candidates"].as_array().unwrap();
    assert!((2..=3).contains(&candidates.len()));
    assert!(candidates.iter().any(|c| c["name"] == "web_fetch"));
    assert!(candidates
        .iter()
        .all(|c| c["summary"].is_string() && c.get("parameters").is_none()));
    assert_eq!(value(2)["loaded"], json!(["web_fetch"]));
    assert_eq!(value(3)["loaded"], json!(["generate_image"]));
    {
        let requests = h.requests.lock().unwrap();
        let menus: Vec<_> = requests
            .iter()
            .filter_map(|r| r["tools"].as_array())
            .collect();
        assert_eq!(menus.len(), 5);
        assert_eq!(menus[0], menus[1]);
        assert_eq!(menus[1], menus[2]);
        assert_eq!(menus[3].len(), menus[0].len() + 1);
        assert_eq!(menus[4].len(), menus[0].len() + 2);
    }
    let outcomes = support::eventually(
        || async {
            sqlx::query_scalar::<_, String>(
                "SELECT json_extract(attributes_json,'$.discoveryOutcome') FROM trace_spans
             WHERE name='tool_search' AND kind='tool_call' ORDER BY 1",
            )
            .fetch_all(h.state.pool().as_ref())
            .await
            .unwrap()
        },
        |rows| rows.len() >= 4,
    )
    .await;
    assert_eq!(outcomes, ["candidates", "loaded", "loaded", "miss"]);
}
