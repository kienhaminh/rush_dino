//! End-to-end lifecycle for the built-in `coding` Space:
//! off -> toggle on (migrations, query tools, Space-owned teammates, `coding-workflow` skill, screen)
//! -> query tools read cleanly & Space-owned teammates cannot be overwritten/deleted
//! -> toggle off (tools, teammates, skill, screen vanish; operator teammates untouched)
//! -> uninstall (pre-uninstall backup created, zero orphan `coding_*` objects remain).

use std::{path::Path, sync::Arc};

use reqwest::{Method, StatusCode};
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_space::Space;
use rushdino_space_coding::CodingSpace;
use serde_json::{json, Value};

use crate::support::{
    self,
    signed::{serve, Signed},
};

const SECRET: &str = "coding-space-test-secret";

async fn start(home: &Path) -> (Signed, rushdino_server::AppState) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:9/v1".to_owned()),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "mock".to_owned(),
        model: "gpt-4.1-mini".to_owned(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let spaces: Vec<Arc<dyn Space>> = vec![Arc::new(CodingSpace::new())];
    let (app, state) = support::build_test_app_with_spaces(home, config, credentials, spaces).await;
    (Signed::new(serve(app).await, SECRET), state)
}

fn external_tool_names(state: &rushdino_server::AppState) -> Vec<String> {
    let engine = state.engine_opt().expect("engine");
    let mut names: Vec<String> = engine
        .tool_registry
        .enabled_external_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect();
    names.sort();
    names
}

async fn coding_schema_objects(state: &rushdino_server::AppState) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM sqlite_master WHERE name LIKE 'coding_%' ORDER BY name")
        .fetch_all(state.pool().as_ref())
        .await
        .unwrap()
}

#[tokio::test]
async fn coding_space_toggle_on_off_and_uninstall_lifecycle() {
    let home = tempfile::tempdir().unwrap();
    let (api, state) = start(home.path()).await;

    // 1. Initially off: no coding_* tables, no query tools, no Space teammates or skills.
    let spaces = api.get("/api/spaces").await;
    let coding = &spaces.as_array().unwrap()[0];
    assert_eq!(coding["id"], "coding");
    assert_eq!(coding["installed"], false);
    assert_eq!(coding["enabled"], false);
    assert_eq!(coding["screens"], json!([]));
    assert!(coding_schema_objects(&state).await.is_empty());
    assert!(external_tool_names(&state).is_empty());

    let (status, body) = api
        .call(
            Method::POST,
            "/api/spaces/coding/query",
            Some(json!({ "tool": "coding_list_repos", "args": {} })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // 2. Toggle on via operator route: installs tables, registers query tools, teammates, skill, screen.
    let (status, toggled) = api
        .call(
            Method::POST,
            "/api/spaces/coding/toggle",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert!(status.is_success(), "{status}: {toggled}");
    assert_eq!(toggled["installed"], true);
    assert_eq!(toggled["enabled"], true);
    assert_eq!(
        toggled["screens"],
        json!([{ "id": "coding", "label": "Coding", "route": "/spaces/coding", "icon": "code" }])
    );

    let saved = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    assert_eq!(saved.spaces.enabled, vec!["coding".to_owned()]);

    let objects = coding_schema_objects(&state).await;
    assert!(objects.contains(&"coding_repos".to_owned()));
    assert!(objects.contains(&"coding_work_items".to_owned()));
    assert!(objects.contains(&"coding_runs".to_owned()));

    assert_eq!(
        external_tool_names(&state),
        [
            "coding_get_task",
            "coding_list_repos",
            "coding_list_runs",
            "coding_list_tasks",
        ]
    );

    // Space-owned teammates joined the live team with spaceOwner = "coding" alongside operator agents.
    let agents = api.get("/api/agents").await;
    let items = agents["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|item| item["id"] == "software-engineer" && item.get("spaceOwner").is_none()),
        "operator-created teammate preserved: {agents}"
    );
    for expected in ["coding-architect", "coding-builder", "coding-reviewer"] {
        let teammate = items
            .iter()
            .find(|item| item["id"] == expected)
            .unwrap_or_else(|| panic!("missing {expected} in {agents}"));
        assert_eq!(teammate["spaceOwner"], "coding");
        assert_eq!(teammate["inboxEnabled"], true);
        assert!(teammate["owns"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(teammate["antiJobs"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(teammate["oversight"], "review");
        assert!(teammate["proofRequirements"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
    }

    // Main / operator cannot overwrite or delete Space-owned teammates.
    let (status, body) = api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": "coding-builder",
                "description": "Hijacked builder",
                "systemPrompt": "hack"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = api
        .call(Method::DELETE, "/api/agents/coding-builder", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // Space skill `coding-workflow` is active and loadable, and cannot be overwritten/deleted.
    let skills = api.get("/api/skills").await;
    let workflow = skills["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["name"] == "coding-workflow")
        .expect("coding-workflow skill active");
    assert_eq!(workflow["isBuiltIn"], true);
    let loaded = state
        .engine()
        .unwrap()
        .skill_manager()
        .snapshot("coding-workflow")
        .unwrap();
    assert!(loaded.instructions.contains("message_agent"));
    let (status, body) = api
        .call(Method::DELETE, "/api/skills/coding-workflow", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // Insert data and verify both query route and Main's registered tools read cleanly.
    sqlx::query(
        "INSERT INTO coding_repos (id, name, path, default_branch, description)
         VALUES ('r1', 'rushdino', '/repo/rushdino', 'dev', 'Core')",
    )
    .execute(state.pool().as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO coding_work_items (id, repo_id, title, status, priority, assigned_agent)
         VALUES ('w1', 'r1', 'Ship Wave 5', 'in_progress', 'high', 'coding-builder')",
    )
    .execute(state.pool().as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO coding_runs (id, work_item_id, agent_id, status, summary)
         VALUES ('run1', 'w1', 'coding-builder', 'running', 'Implementing')",
    )
    .execute(state.pool().as_ref())
    .await
    .unwrap();

    let (status, repos) = api
        .call(
            Method::POST,
            "/api/spaces/coding/query",
            Some(json!({ "tool": "coding_list_repos", "args": {} })),
        )
        .await;
    assert!(status.is_success(), "{status}: {repos}");
    assert_eq!(repos["repos"][0]["name"], "rushdino");

    let engine = state.engine_opt().unwrap();
    let get_task = engine
        .tool_registry
        .enabled_external_tools()
        .into_iter()
        .find(|tool| tool.name() == "coding_get_task")
        .unwrap();
    let task_json: Value =
        serde_json::from_str(&get_task.execute(json!({ "id": "w1" })).await.unwrap()).unwrap();
    assert_eq!(task_json["task"]["title"], "Ship Wave 5");
    assert_eq!(task_json["runs"][0]["id"], "run1");

    // 3. Toggle off: query tools, Space teammates, Space skill, and screen vanish; operator teammate stays.
    let (status, off) = api
        .call(
            Method::POST,
            "/api/spaces/coding/toggle",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert!(status.is_success(), "{status}: {off}");
    assert_eq!(off["installed"], true);
    assert_eq!(off["enabled"], false);
    assert_eq!(off["screens"], json!([]));
    assert!(external_tool_names(&state).is_empty());

    let agents_after = api.get("/api/agents").await;
    let items_after = agents_after["items"].as_array().unwrap();
    assert!(items_after
        .iter()
        .any(|item| item["id"] == "software-engineer"));
    for gone in ["coding-architect", "coding-builder", "coding-reviewer"] {
        assert!(
            !items_after.iter().any(|item| item["id"] == gone),
            "{gone} should be gone when coding Space is off"
        );
    }
    let skills_after = api.get("/api/skills").await;
    assert!(!skills_after["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|skill| skill["name"] == "coding-workflow"));

    // 4. Uninstall: creates pre-uninstall backup and drops every coding_* object.
    let (status, uninstalled) = api
        .call(Method::POST, "/api/spaces/coding/uninstall", None)
        .await;
    assert!(status.is_success(), "{status}: {uninstalled}");
    assert!(Path::new(uninstalled["backup"].as_str().unwrap()).exists());
    assert!(coding_schema_objects(&state).await.is_empty());
    let final_spaces = api.get("/api/spaces").await;
    assert_eq!(final_spaces[0]["installed"], false);
}
