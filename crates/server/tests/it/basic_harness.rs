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

fn assert_main_chat_prompt(system: &str) {
    assert!(system.starts_with("# Identity\n\nYou are Dino."));
    assert_eq!(
        system
            .lines()
            .filter(|line| line.starts_with("# "))
            .collect::<Vec<_>>(),
        [
            "# Identity",
            "# Operating Principles",
            "# Understanding the Request",
            "# Judgment",
            "# Execution",
            "# Collaboration",
            "# Quality",
            "# Learning",
            "# Communication",
            "# Environment"
        ]
    );
    let shared = rushdino_agent::system_prompt::SYSTEM_PROMPT.trim();
    assert_eq!(system.matches(shared).count(), 1);
    assert_eq!(
        system
            .matches("Start clear requests and assigned tasks directly")
            .count(),
        1
    );
    assert_eq!(system.matches("After a confirmed save").count(), 1);
    let (identity, environment) = system.split_once(shared).unwrap();
    let instructions = rushdino_common::bot_identity::MAIN_INSTRUCTIONS.trim();
    assert_eq!(identity.matches(instructions).count(), 1);
    assert!(!identity.contains("## Role"));
    let delivery = rushdino_agent::reply_surface::WIDE_CHAT_HINT.trim();
    assert_eq!(system.matches(delivery).count(), 1);
    assert!(environment.contains(delivery));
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
    // The importer stores one record per paragraph. Only the matching one belongs in recall.
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The price page lists every plan in euros.\n\nPRIVATE_TAIL_MARKER\n",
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
        [
            "bash",
            "read",
            "send_user",
            "skills",
            "tool_search",
            "update_plan"
        ]
    );
    let definition = |name: &str| {
        let tool = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["function"]["name"] == name)
            .unwrap();
        &tool["function"]
    };
    let description = |name: &str| definition(name)["description"].as_str().unwrap();
    // The shell schema includes background process controls.
    // Keep a separate budget so this addition cannot hide growth in the other tools.
    let (shell, definitions): (Vec<_>, Vec<_>) = request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| {
            let f = &tool["function"];
            format!(
                "{}\n{}\n{}",
                f["name"].as_str().unwrap(),
                f["description"].as_str().unwrap(),
                f["parameters"]
            )
        })
        .partition(|definition| definition.starts_with("bash\n"));
    let system = system_text(&request);
    let instructions = system.chars().count();
    let tools = definitions.join("\n\n").chars().count();
    let shell_size = shell[0].chars().count();
    assert!(
        shell_size <= 4_096,
        "Shell tool definition grew to {shell_size} characters"
    );
    assert!(
        instructions <= 3_716,
        "Desktop instructions grew to {instructions} characters"
    );
    assert!(
        tools <= 5_768,
        "Desktop tool definitions grew to {tools} characters"
    );
    let path = definition("read")["parameters"]["properties"]["path"]["description"]
        .as_str()
        .unwrap();
    assert!(path.contains("rushdino://source/<id>"));
    assert!(path.contains("rushdino://space/<space_id>/<encoded_path>"));
    assert!(description("skills").contains("SKILL.md"));
    assert!(!description("send_user").contains("starting agreed"));
    let search = description("tool_search");
    assert!(search.contains("exact name") && !search.contains("English"));
    assert_eq!(
        system
            .matches("Use specialist skills when they materially improve the result")
            .count(),
        1
    );
    assert_eq!(system.matches("look them up early").count(), 0);
    assert!(!system.contains("target=client"), "{system}");
    assert_main_chat_prompt(&system);
    assert!(
        !system.contains("Tool name index") && !system.contains("operator-only"),
        "the tool schemas list the tools and the server refuses operator-only actions: {system}"
    );
    assert!(
        !system.contains("PRIVATE_TAIL_MARKER"),
        "Memory leaked into system prompt: {system}"
    );
    assert!(
        !system.contains("The price page lists every plan in euros."),
        "Memory leaked into system prompt: {system}"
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
    let note = "The price page lists every plan in euros.";
    assert_eq!(sent.matches(note).count(), 1);
    assert!(messages.iter().any(|message| {
        message["role"] == "user" && text(message).contains(note) && message != last
    }));
    assert!(!sent.contains("PRIVATE_TAIL_MARKER"));
    assert!(!sent.contains("## Context Map"));
    assert!(!system.contains("## Peer Bots"));
}

#[tokio::test]
async fn main_uses_the_same_guidance_before_and_after_discovery_in_a_session() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |_| {}).await;
    let (status, session) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/conversations",
            Some(json!({"source": "session", "title": "Analysis"})),
        )
        .await;
    assert!(status.is_success(), "{session}");
    let chat = session["id"].as_str().unwrap();
    let (_, first) = h
        .tool_request(chat, "tool_search", json!({"query": "message_bot"}))
        .await;
    let updated = h
        .api
        .post(
            "/api/bots",
            json!({"name":"main", "teamRole":"Studio Lead", "description":"Routes incoming studio work"}),
        )
        .await;
    assert_eq!(updated["teamRole"], "Studio Lead");
    assert_eq!(updated["description"], "Routes incoming studio work");
    let (_, next) = h
        .tool_request(chat, "tool_search", json!({"query": "group_chat"}))
        .await;
    let guide = system_text(&first);
    assert_main_chat_prompt(&guide);
    assert!(!guide.contains("Teammate roster"));
    assert_eq!(
        guide
            .matches("Use specialist skills when they materially improve the result")
            .count(),
        1
    );
    assert_eq!(guide, system_text(&next));
    assert!(!next["messages"]
        .to_string()
        .contains("Routes incoming studio work"));
    assert!(tool_names(&first).iter().any(|name| name == "message_bot"));
    assert!(tool_names(&next).iter().any(|name| name == "group_chat"));
    assert!(!guide.contains("## Peer Bots"));
    h.stop().await;
}

#[tokio::test]
async fn disabled_discovery_does_not_direct_main_to_unavailable_tools() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |config| {
        config.capabilities.disabled_tools = vec!["skills".into(), "message_bot".into()];
    })
    .await;
    let (_, request) = h
        .tool_request("desktop", "tool_search", json!({"query":"*"}))
        .await;
    let guide = system_text(&request);
    assert!(!guide.contains("look them up early"));
    assert!(!guide.contains("my_board"));
    assert!(!tool_names(&request).iter().any(|name| name == "skills"));
    let search = request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "tool_search")
        .unwrap();
    let hint = search["function"]["description"].as_str().unwrap();
    assert!(!hint.contains("skills") && !hint.contains("message_bot"));
    h.stop().await;
}

#[tokio::test]
async fn main_can_delegate_without_group_chat() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |config| {
        config.capabilities.disabled_tools = vec!["group_chat".into()];
    })
    .await;
    let (_, request) = h
        .tool_request(
            "desktop",
            "tool_search",
            json!({"query":"manage_bots, tasks"}),
        )
        .await;
    let names = tool_names(&request);
    assert!(names.iter().any(|name| name == "manage_bots"));
    assert!(!names.iter().any(|name| name == "group_chat"));
    let guide = system_text(&request);
    assert!(guide.contains("Use tasks for assignments"));
    assert!(guide.contains("messages for discussion"));
    assert!(!guide.contains("team_room"));
    assert!(!guide.contains("reuse a suitable group"));
    assert!(guide.contains("Obtain required approvals"));
    assert!(tool_names(&request).iter().any(|name| name == "tasks"));
    let tasks = request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "tasks")
        .unwrap();
    let description = tasks["function"]["description"].as_str().unwrap();
    assert!(!description.contains("Create all parts"));
    assert!(description.contains("in one turn"));
    let fields = &tasks["function"]["parameters"]["properties"];
    assert!(fields["mode"].to_string().contains("tracking"));
    assert!(fields["offset"]["description"]
        .as_str()
        .unwrap()
        .contains("50"));

    assert_eq!(
        tasks["function"]["parameters"]["properties"]["action"]["enum"],
        json!([
            "create",
            "activate",
            "mark_done",
            "list",
            "cancel",
            "revise",
            "reassign",
            "resume"
        ])
    );
    h.stop().await;
}

#[tokio::test]
async fn workspace_discovers_and_loads_bundled_guidance_on_demand() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |_| {}).await;
    let results = h
        .steps(
            "desktop",
            vec![
                vec![(
                    "skills",
                    json!({"action":"search","query":"manage bots team_role"}),
                )],
                vec![("skills", json!({"action":"load","name":"manage-bots"}))],
                vec![("skills", json!({"action":"search","query":"video editing"}))],
                vec![("skills", json!({"action":"load","name":"video-editing"}))],
            ],
        )
        .await;
    let found: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
    let loaded: Value = serde_json::from_str(results[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(found["skills"][0]["name"], "manage-bots");
    assert_eq!(loaded["name"], found["skills"][0]["name"]);
    assert!(loaded["instructions"]
        .as_str()
        .unwrap()
        .contains("display_name"));
    let found: Value = serde_json::from_str(results[2]["content"].as_str().unwrap()).unwrap();
    let loaded: Value = serde_json::from_str(results[3]["content"].as_str().unwrap()).unwrap();
    assert_eq!(found["skills"][0]["name"], "video-editing");
    assert_eq!(loaded["name"], found["skills"][0]["name"]);
    assert!(loaded["instructions"]
        .as_str()
        .unwrap()
        .contains("references/editing.md"));
    h.stop().await;
}

#[tokio::test]
async fn discovery_lists_only_permitted_names_and_appends_schemas_once() {
    let home = tempfile::tempdir().unwrap();
    let h = support::tool_llm::ToolHarness::start(home.path(), |config| {
        config.capabilities.disabled_tools = vec!["browser_user".into()];
    })
    .await;
    let results = h
        .steps(
            "desktop",
            vec![
                vec![("tool_search", json!({"query":"*"}))],
                vec![("tool_search", json!({"query":"message_bot"}))],
                vec![("tool_search", json!({"query":"message_bot, space"}))],
                vec![(
                    "tool_search",
                    json!({"query":"tasks, manage_bots, history"}),
                )],
                vec![("tool_search", json!({"query":"web_fetch, history"}))],
                vec![("tool_search", json!({"query":"watch a video"}))],
            ],
        )
        .await;
    let listing: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
    let available = listing["available"].as_array().unwrap();
    for name in [
        "message_bot",
        "space",
        "tasks",
        "manage_bots",
        "history",
        "web_fetch",
        "video",
    ] {
        assert!(available.contains(&json!(name)), "{listing}");
    }
    for name in [
        "bash",
        "read",
        "send_user",
        "skills",
        "tool_search",
        "update_plan",
        "browser_user",
    ] {
        assert!(!available.contains(&json!(name)), "{listing}");
    }
    let requests = h.requests.lock().unwrap();
    let menus: Vec<_> = requests
        .iter()
        .filter_map(|r| r["tools"].as_array())
        .collect();
    assert_eq!(menus.len(), 7);
    assert_eq!(menus[0], menus[1]);
    for (step, name) in [(2, "message_bot"), (3, "space")] {
        let menu = menus[step];
        assert!(menu.starts_with(menus[step - 1]));
        assert_eq!(menu.len(), menus[step - 1].len() + 1);
        assert_eq!(menu.last().unwrap()["function"]["name"], name);
    }
    for (step, expected) in [
        (4, vec!["tasks", "manage_bots", "history"]),
        (5, vec!["web_fetch"]),
        (6, vec!["video"]),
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
        let discovery = menus[0]
            .iter()
            .find(|t| t["function"]["name"] == "tool_search")
            .unwrap();
        let description = discovery["function"]["description"].as_str().unwrap();
        assert!(description.split_whitespace().any(|s| s == "message_bot"));
        assert!(!description.contains("manage_bots"));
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
