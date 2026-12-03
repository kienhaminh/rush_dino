//! A Space switched on through `PATCH /api/config` gives Main its functions, keeps them across an
//! engine rebuild, and can only be uninstalled through `/api/spaces` once it is off.
use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use reqwest::{Method, StatusCode};
use rushdino_agent::Tool;
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_space::{Space, SpaceMigration, SpaceReader, SpaceScreenSpec};
use serde_json::{json, Value};

use crate::support::{
    self,
    signed::{serve, Signed},
};

const SECRET: &str = "spaces-test-secret";

struct Count(SpaceReader, &'static str);

#[async_trait]
impl Tool for Count {
    fn name(&self) -> &str {
        self.1
    }
    fn description(&self) -> &str {
        "Count notes"
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }
    async fn execute_with_context(
        &self,
        _ctx: &rushdino_agent::ToolContext,
        _args: Value,
    ) -> rushdino_common::Result<String> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notes_items")
            .fetch_one(self.0.pool())
            .await?;
        Ok(count.to_string())
    }
}

static MIGRATIONS: [SpaceMigration; 1] = [SpaceMigration::static_new(
    1,
    "items",
    "CREATE TABLE notes_items (body TEXT); INSERT INTO notes_items VALUES ('a');",
)];

struct Notes {
    id: &'static str,
    tool: &'static str,
}

impl Space for Notes {
    fn id(&self) -> &str {
        self.id
    }
    fn description(&self) -> &str {
        "notes"
    }
    fn migrations(&self) -> &[SpaceMigration] {
        &MIGRATIONS
    }
    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(Count(reader, self.tool))]
    }
    fn screens(&self) -> Vec<SpaceScreenSpec> {
        if self.id == "notes" {
            vec![SpaceScreenSpec {
                id: "notes".to_owned(),
                label: "Notes".to_owned(),
                route: "/spaces/notes".to_owned(),
                icon: "file-text".to_owned(),
            }]
        } else {
            Vec::new()
        }
    }
}

async fn start_with_spaces(
    home: &Path,
    spaces: Vec<Arc<dyn Space>>,
) -> (Signed, rushdino_server::AppState) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    // An engine is built from this profile; nothing in these tests asks it for a reply.
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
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
            api_key: None,
            access_token: Some("test-key".to_owned()),
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let (app, state) = support::build_test_app_with_spaces(home, config, credentials, spaces).await;
    (Signed::new(serve(app).await, SECRET), state)
}

async fn start(home: &Path) -> (Signed, rushdino_server::AppState) {
    start_with_spaces(
        home,
        vec![
            Arc::new(Notes {
                id: "notes",
                tool: "notes_count",
            }),
            // Its function breaks the naming rule, so it can never switch on.
            Arc::new(Notes {
                id: "broken",
                tool: "count",
            }),
        ],
    )
    .await
}

fn main_functions(state: &rushdino_server::AppState) -> Vec<String> {
    let engine = state.engine_opt().expect("an engine is running");
    let mut names: Vec<String> = engine
        .tool_registry
        .enabled_external_tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect();
    names.sort();
    names
}

async fn switch(api: &Signed, enabled: &[&str]) {
    let (status, body) = api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({ "spaces": { "enabled": enabled } })),
        )
        .await;
    assert!(status.is_success(), "{status}: {body}");
}

fn view<'a>(spaces: &'a Value, id: &str) -> &'a Value {
    spaces
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["id"] == id)
        .unwrap_or_else(|| panic!("{id} listed in {spaces}"))
}

#[tokio::test]
async fn a_space_switched_through_config_reaches_main_and_uninstalls_only_when_off() {
    let home = tempfile::tempdir().unwrap();
    let (api, state) = start(home.path()).await;
    let spaces = api.get("/api/spaces").await;
    assert_eq!(view(&spaces, "notes")["installed"], false, "{spaces}");
    assert_eq!(view(&spaces, "notes")["screens"], json!([]));
    assert!(main_functions(&state).is_empty());

    switch(&api, &["notes", "broken"]).await;
    let spaces = api.get("/api/spaces").await;
    let notes = view(&spaces, "notes");
    assert_eq!(
        (&notes["installed"], &notes["enabled"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(
        notes["screens"],
        json!([{ "id": "notes", "label": "Notes", "route": "/spaces/notes", "icon": "file-text" }])
    );
    let broken = view(&spaces, "broken");
    assert_eq!(broken["enabled"], false, "{spaces}");
    assert!(
        broken["error"]
            .as_str()
            .is_some_and(|e| e.contains("notes_") || e.contains("broken_")),
        "a Space that stays off says why: {spaces}"
    );
    assert_eq!(main_functions(&state), ["notes_count"]);

    let before = state.engine_opt().unwrap();
    rushdino_server::refresh_engine_provider(&state)
        .await
        .unwrap();
    assert!(
        !Arc::ptr_eq(&before, &state.engine_opt().unwrap()),
        "the refresh built a new engine"
    );
    assert_eq!(
        main_functions(&state),
        ["notes_count"],
        "a rebuilt engine gets the functions of the Spaces that are on"
    );

    let (status, body) = api
        .call(Method::POST, "/api/spaces/notes/uninstall", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("space_enabled"), "{body}");

    switch(&api, &[]).await;
    assert!(main_functions(&state).is_empty());
    assert_eq!(
        view(&api.get("/api/spaces").await, "notes")["screens"],
        json!([])
    );
    let (status, body) = api
        .call(Method::POST, "/api/spaces/notes/uninstall", None)
        .await;
    assert!(status.is_success(), "{status}: {body}");
    assert!(
        Path::new(body["backup"].as_str().unwrap()).exists(),
        "{body}"
    );
    assert_eq!(
        view(&api.get("/api/spaces").await, "notes")["installed"],
        false
    );
}

#[tokio::test]
async fn uninstalling_failed_space_clears_enabled_config_and_error() {
    use std::sync::atomic::{AtomicBool, Ordering};

    static FLAKY_MIGRATIONS: [SpaceMigration; 1] = [SpaceMigration::static_new(
        1,
        "items",
        "CREATE TABLE flaky_items (body TEXT);",
    )];

    struct FlakySpace {
        fail_tool: Arc<AtomicBool>,
    }

    impl Space for FlakySpace {
        fn id(&self) -> &str {
            "flaky"
        }
        fn description(&self) -> &str {
            "flaky"
        }
        fn migrations(&self) -> &[SpaceMigration] {
            &FLAKY_MIGRATIONS
        }
        fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
            let name = if self.fail_tool.load(Ordering::SeqCst) {
                "bad_tool"
            } else {
                "flaky_count"
            };
            vec![Arc::new(Count(reader, name))]
        }
    }

    let fail_tool = Arc::new(AtomicBool::new(false));
    let home = tempfile::tempdir().unwrap();
    let (api, state) = start_with_spaces(
        home.path(),
        vec![Arc::new(FlakySpace {
            fail_tool: fail_tool.clone(),
        })],
    )
    .await;

    // 1. Install cleanly once so it exists in the ledger.
    switch(&api, &["flaky"]).await;
    assert_eq!(view(&api.get("/api/spaces").await, "flaky")["installed"], true);

    // 2. Turn off, then break its startup and re-enable so it stays installed+errored in config.spaces.enabled.
    switch(&api, &[]).await;
    fail_tool.store(true, Ordering::SeqCst);
    switch(&api, &["flaky"]).await;
    let spaces = api.get("/api/spaces").await;
    let flaky = view(&spaces, "flaky");
    assert_eq!(flaky["installed"], true, "{spaces}");
    assert_eq!(flaky["enabled"], false, "{spaces}");
    assert!(flaky["error"].as_str().is_some(), "{spaces}");
    assert!(
        AppConfig::load_from_path(&home.path().join("config.toml"))
            .unwrap()
            .spaces
            .enabled
            .contains(&"flaky".to_owned())
    );

    // 3. Uninstalling the failed Space must remove it from config.spaces.enabled and clear its error.
    let (status, body) = api
        .call(Method::POST, "/api/spaces/flaky/uninstall", None)
        .await;
    assert!(status.is_success(), "{status}: {body}");

    let spaces_after = api.get("/api/spaces").await;
    let flaky_after = view(&spaces_after, "flaky");
    assert_eq!(flaky_after["installed"], false, "{spaces_after}");
    assert_eq!(flaky_after["enabled"], false, "{spaces_after}");
    assert!(flaky_after["error"].is_null(), "{spaces_after}");
    assert!(
        !AppConfig::load_from_path(&home.path().join("config.toml"))
            .unwrap()
            .spaces
            .enabled
            .contains(&"flaky".to_owned()),
        "failed Space must be removed from config.spaces.enabled on uninstall"
    );
    assert!(
        !state.config().spaces.enabled.contains(&"flaky".to_owned()),
        "live runtime config must reflect cleared spaces.enabled"
    );
}

#[tokio::test]
async fn toggle_enable_seeds_starter_bots_on_first_enable() {
    struct NotesWithBots;

    impl Space for NotesWithBots {
        fn id(&self) -> &str {
            "notes"
        }
        fn description(&self) -> &str {
            "notes with bots"
        }
        fn migrations(&self) -> &[SpaceMigration] {
            &MIGRATIONS
        }
        fn main_tools(&self, _reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
            Vec::new()
        }
        fn starter_bots(&self) -> Vec<rushdino_space::SpaceTeammateSpec> {
            vec![rushdino_space::SpaceTeammateSpec {
                name: "notes-scribe".to_owned(),
                display_name: Some("Notes Scribe".to_owned()),
                description: "Scribe".to_owned(),
                system_prompt: "Take notes.".to_owned(),
                ..Default::default()
            }]
        }
    }

    let home = tempfile::tempdir().unwrap();
    let (api, state) = start_with_spaces(home.path(), vec![Arc::new(NotesWithBots)]).await;
    let bots_before = state.engine_opt().unwrap().agent_manager().list();
    assert!(!bots_before.iter().any(|b| b.name == "notes-scribe"));

    let (status, body) = api
        .call(
            Method::POST,
            "/api/spaces/notes/toggle",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let bots_after = state.engine_opt().unwrap().agent_manager().list();
    assert!(
        bots_after.iter().any(|b| b.name == "notes-scribe"),
        "toggling an un-installed Space on for the first time must seed its starter bots"
    );
}

#[tokio::test]
async fn folder_space_package_installs_queries_and_uninstalls_from_empty_default() {
    let home = tempfile::tempdir().unwrap();
    let pkg_src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(pkg_src.path().join("migrations")).unwrap();
    std::fs::write(
        pkg_src.path().join("space.toml"),
        r#"
id = "todo"
version = "0.2.0"
description = "Todo module"

[[queries]]
name = "todo_count"
description = "Count todo rows"
sql = "SELECT COUNT(*) AS count FROM todo_items"
"#,
    )
    .unwrap();
    std::fs::write(
        pkg_src.path().join("migrations/001_init.sql"),
        "CREATE TABLE todo_items (id INTEGER PRIMARY KEY, title TEXT NOT NULL);
         INSERT INTO todo_items (title) VALUES ('first'), ('second');",
    )
    .unwrap();

    let (api, state) = start_with_spaces(home.path(), Vec::new()).await;

    assert_eq!(api.get("/api/spaces").await, json!([]));

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": pkg_src.path().to_str().unwrap() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    assert_eq!(installed["id"], "todo");
    assert_eq!(installed["version"], "0.2.0");
    assert_eq!(installed["installed"], true);
    assert_eq!(installed["enabled"], true);
    assert!(home.path().join("spaces/todo/space.toml").is_file());
    assert_eq!(main_functions(&state), ["todo_count"]);

    let (status, query_res) = api
        .call(
            Method::POST,
            "/api/spaces/todo/query",
            Some(json!({ "tool": "todo_count", "args": {} })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{query_res}");
    assert_eq!(query_res["rows"][0]["count"], 2);

    let (status, _) = api
        .call(
            Method::POST,
            "/api/spaces/todo/toggle",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(main_functions(&state).is_empty());

    let (status, uninst) = api
        .call(Method::POST, "/api/spaces/todo/uninstall", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{uninst}");
    assert!(!home.path().join("spaces/todo").exists());
    assert_eq!(api.get("/api/spaces").await, json!([]));
}

#[tokio::test]
async fn builtin_build_space_installs_enforces_skill_screens_and_rejects_routes_when_off() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let (api, state) = start_with_spaces(home.path(), Vec::new()).await;

    // Build routes refuse cleanly with 409 space_disabled while Build is not enabled.
    let (status, off_res) = api
        .call(Method::GET, "/api/spaces/build/sessions", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{off_res}");
    assert!(
        off_res["error"]
            .as_str()
            .is_some_and(|msg| msg.starts_with("space_disabled")),
        "{off_res}"
    );

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:build" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    assert_eq!(installed["id"], "build");
    assert_eq!(installed["installed"], true);
    assert_eq!(installed["enabled"], true);
    assert_eq!(installed["screens"][0]["route"], "/spaces/build");
    assert!(
        main_functions(&state).contains(&"build_space".to_owned()),
        "enabling build exposes build_space: {:?}",
        main_functions(&state)
    );
    assert!(!main_functions(&state).contains(&"research_space".to_owned()));

    let skills = api.get("/api/skills").await;
    let workflow = skills["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skill| skill["name"] == "build-workflow")
        .expect("build-workflow skill active");
    assert_eq!(workflow["isBuiltIn"], true);
    let loaded = state
        .engine()
        .unwrap()
        .skill_manager()
        .snapshot("build-workflow")
        .unwrap();
    assert!(loaded.instructions.contains("message_agent"));
    let (status, body) = api
        .call(Method::DELETE, "/api/skills/build-workflow", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, repos) = api
        .call(
            Method::POST,
            "/api/spaces/build/query",
            Some(json!({ "tool": "build_list_repos", "args": {} })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repos}");

    let (status, refused) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": home.path() })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let (status, unregistered) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Auth overhaul", "repoPath": repo_dir.path() })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{unregistered}");

    let (status, repo) = api
        .call(
            Method::POST,
            "/api/spaces/build/repos",
            Some(json!({ "path": repo_dir.path().to_str().unwrap(), "name": "demo" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{repo}");
    assert_eq!(repo["name"], "demo");
    assert_eq!(repo.get("sourceUrl"), Some(&Value::Null));

    let (status, session) = api
        .call(
            Method::POST,
            "/api/spaces/build/sessions",
            Some(json!({ "title": "Auth overhaul", "repoId": repo["id"] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["status"], "intake");

    let spaces_after = api.get("/api/spaces").await;
    let build_view = spaces_after
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["id"] == "build")
        .expect("build space view");
    assert_eq!(build_view["leadBot"], "build-lead");
    assert_eq!(build_view["bots"].as_array().unwrap().len(), 5);

    let agents_on = api.get("/api/agents").await;
    let build_agents: Vec<&Value> = agents_on["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|agent| agent["spaceId"] == "build")
        .collect();
    assert_eq!(build_agents.len(), 5, "{build_agents:?}");
    for expected in ["build-eng-lead", "build-qa"] {
        assert!(
            build_agents.iter().any(|agent| agent["id"] == expected),
            "missing {expected} in build_agents"
        );
    }
    assert!(
        build_agents
            .iter()
            .all(|agent| agent.get("spaceOwner").is_none_or(Value::is_null)),
        "seeded bots must be normal SQLite user bots without spaceOwner"
    );
    let lead = build_agents
        .iter()
        .find(|agent| agent["id"] == "build-lead")
        .expect("build-lead seeded");
    assert_eq!(lead["spaceLead"], true);

    let (status, custom_build_bot) = api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": "build-docs",
                "description": "Custom build docs helper",
                "spaceId": "build",
                "create": true
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{custom_build_bot}");
    assert_eq!(custom_build_bot["spaceId"], "build");

    let (status, off) = api
        .call(
            Method::POST,
            "/api/spaces/build/toggle",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["enabled"], false);
    assert_eq!(off["screens"], json!([]));
    assert!(
        !main_functions(&state).contains(&"build_space".to_owned()),
        "disabling build removes build_space: {:?}",
        main_functions(&state)
    );

    let agents_off = api.get("/api/agents").await;
    assert_eq!(
        agents_off["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|agent| agent["id"] == "build-lead" || agent["id"] == "build-qa")
            .count(),
        2,
        "disabling build keeps seeded starter bots as normal user bots"
    );
    let (del_status, del_body) = api
        .call(Method::DELETE, "/api/agents/build-qa", None)
        .await;
    assert_eq!(del_status, StatusCode::OK, "seeded bot must be deletable: {del_body}");

    let (status, body) = api
        .call(
            Method::POST,
            "/api/spaces/build/query",
            Some(json!({ "tool": "build_list_repos", "args": {} })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, sess_off) = api
        .call(Method::GET, "/api/spaces/build/sessions", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{sess_off}");

    let skills_after = api.get("/api/skills").await;
    assert!(!skills_after["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|skill| skill["name"] == "build-workflow"));

    let (status, uninst) = api
        .call(Method::POST, "/api/spaces/build/uninstall", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{uninst}");
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
async fn builtin_research_space_branches_experiments_and_records_runs_and_papers() {
    let home = tempfile::tempdir().unwrap();
    let repo_dir = tempfile::tempdir().unwrap();
    let repo = repo_dir.path();
    git(repo, &["init", "-q", "-b", "main"]);
    git(
        repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    let (api, state) = start_with_spaces(home.path(), Vec::new()).await;

    let (status, off) = api
        .call(Method::GET, "/api/spaces/research/projects", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{off}");

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:research" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    assert_eq!(installed["enabled"], true);
    assert_eq!(installed["screens"][0]["route"], "/spaces/research");
    assert!(main_functions(&state).contains(&"research_space".to_owned()));

    let (status, refused) = api
        .call(
            Method::POST,
            "/api/spaces/research/projects",
            Some(json!({ "path": home.path() })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let (status, project) = api
        .call(
            Method::POST,
            "/api/spaces/research/projects",
            Some(json!({ "path": repo.to_str().unwrap(), "name": "Oversight" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    assert_eq!(project["primaryMetric"], "success");
    let project_id = project["id"].as_str().unwrap();

    let create = |title: &str, parent: Option<&str>| {
        json!({ "projectId": project_id, "title": title, "parentId": parent,
                "hypothesis": "Asking first helps", "command": "uv run eval.py" })
    };
    let (status, base) = api
        .call(
            Method::POST,
            "/api/spaces/research/experiments",
            Some(create("Baseline", None)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{base}");
    assert_eq!(base["branchName"], "orx/baseline");
    assert_eq!(base["baseBranch"], "main");
    assert_eq!(base["status"], "planned");
    let (status, child) = api
        .call(
            Method::POST,
            "/api/spaces/research/experiments",
            Some(create("Ask first", base["id"].as_str())),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{child}");
    assert_eq!(child["branchName"], "orx/ask-first");
    assert_eq!(child["baseBranch"], "orx/baseline");
    // Branches are created without a checkout: the working tree stays on main.
    assert_eq!(git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
    assert!(git(repo, &["branch", "--list", "orx/*"]).contains("orx/ask-first"));

    let child_id = child["id"].as_str().unwrap();
    let (status, run) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/experiments/{child_id}/runs"),
            Some(json!({ "backend": "Modal", "sessionsTotal": 40,
                         "metrics": { "success": 70.0 }, "series": [60.0, 70.0] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    assert_eq!(run["label"], "r-0001");
    assert_eq!(run["backend"], "modal");
    assert_eq!(run["status"], "running");
    let (status, bad) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/experiments/{child_id}/runs"),
            Some(json!({ "status": "exploded" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

    let project_view = api
        .get(&format!("/api/spaces/research/projects/{project_id}"))
        .await;
    assert_eq!(project_view["project"]["experimentCount"], 2);
    assert_eq!(project_view["project"]["liveRunCount"], 1);

    let (status, done) = api
        .call(
            Method::PATCH,
            &format!("/api/spaces/research/runs/{}", run["id"].as_str().unwrap()),
            Some(json!({ "status": "done", "sessionsDone": 40, "metrics": { "success": 75.1 } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert!(done["finishedAt"].is_string());

    let (status, bad_paper) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/projects/{project_id}/papers"),
            Some(json!({ "title": "Agents", "url": "javascript:alert(1)" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_paper}");
    let (status, paper) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/projects/{project_id}/papers"),
            Some(
                json!({ "title": "Agents that learn", "source": "arXiv 2026",
                         "url": "https://arxiv.org/abs/1", "quote": "Ask first.",
                         "experimentId": child_id }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{paper}");

    let detail = api
        .get(&format!("/api/spaces/research/experiments/{child_id}"))
        .await;
    assert_eq!(detail["experiment"]["metrics"]["success"], 75.1);
    assert_eq!(detail["parent"]["id"], base["id"]);
    assert_eq!(detail["runs"][0]["series"], json!([60.0, 70.0]));
    assert_eq!(detail["papers"][0]["title"], "Agents that learn");

    // Runs recorded within the same second still read newest first.
    let (status, _) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/experiments/{child_id}/runs"),
            Some(json!({ "metrics": { "success": 80.0 } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let detail = api
        .get(&format!("/api/spaces/research/experiments/{child_id}"))
        .await;
    assert_eq!(detail["experiment"]["metrics"]["success"], 80.0);
    assert_eq!(detail["runs"][0]["label"], "r-0002");

    let (status, updated) = api
        .call(
            Method::PATCH,
            &format!(
                "/api/spaces/research/experiments/{}",
                base["id"].as_str().unwrap()
            ),
            Some(json!({ "status": "frozen" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["status"], "frozen");

    // A HEAD the folder's turns could plant never reaches git as an option.
    let marker = repo_dir.path().join("editor-ran");
    let sha = git(repo, &["rev-parse", "HEAD"]);
    std::fs::write(
        repo.join(".git/refs/heads/--edit-description"),
        format!("{sha}\n"),
    )
    .unwrap();
    std::fs::write(
        repo.join(".git/HEAD"),
        "ref: refs/heads/--edit-description\n",
    )
    .unwrap();
    git(
        repo,
        &[
            "config",
            "core.editor",
            &format!("touch {}", marker.display()),
        ],
    );
    let (status, planted) = api
        .call(
            Method::POST,
            "/api/spaces/research/experiments",
            Some(create("Planted head", None)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{planted}");
    assert_eq!(planted["branchName"], "orx/planted-head");
    assert!(!marker.exists(), "git ran the repository's editor");
    std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

    // While a teammate task on one experiment's mission is open, another cannot start.
    let pool = state.pool();
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, state, created_at, mission_id) \
         VALUES ('busy-1', 'scout', 'main', 'run it', 'pending', '2026-01-01T00:00:00Z', ?1)",
    )
    .bind(base["missionId"].as_str().unwrap())
    .execute(pool.as_ref())
    .await
    .unwrap();
    let (status, busy) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/experiments/{child_id}/messages"),
            Some(json!({ "message": "run it" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{busy}");
    assert!(busy.to_string().contains("experiment_busy"), "{busy}");
    let before = api
        .get(&format!("/api/spaces/research/projects/{project_id}"))
        .await["project"]["experimentCount"]
        .clone();
    let (status, refused) = api
        .call(
            Method::POST,
            "/api/spaces/research/experiments",
            Some(json!({ "projectId": project_id, "title": "Too soon", "initialMessage": "go" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(refused.to_string().contains("experiment_busy"), "{refused}");
    let after = api
        .get(&format!("/api/spaces/research/projects/{project_id}"))
        .await["project"]["experimentCount"]
        .clone();
    assert_eq!(
        before, after,
        "a refused first turn left an experiment behind"
    );
    assert!(!git(repo, &["branch", "--list", "orx/*"]).contains("too-soon"));

    // A task waiting for a teammate who cannot take it never locks the project.
    sqlx::query("UPDATE agent_messages SET to_agent = 'gone' WHERE id = 'busy-1'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (status, free) = api
        .call(
            Method::POST,
            &format!("/api/spaces/research/experiments/{child_id}/messages"),
            Some(json!({ "message": "run it" })),
        )
        .await;
    assert!(
        !free.to_string().contains("experiment_busy"),
        "{status} {free}"
    );

    let child_mission = child["missionId"].as_str().unwrap();
    rushdino_agent::mission_folders::pin(pool.as_ref(), child_mission, repo)
        .await
        .unwrap();
    let (status, deleted) = api
        .call(
            Method::DELETE,
            &format!("/api/spaces/research/experiments/{child_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    // A deleted experiment's turns lose their folder: they stop rather than run unfenced.
    assert!(
        rushdino_agent::mission_folders::folder_for(pool.as_ref(), Some(child_mission))
            .await
            .is_err()
    );
    let (status, _) = api
        .call(
            Method::DELETE,
            &format!("/api/spaces/research/projects/{project_id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(repo.join(".git").exists());
}

#[tokio::test]
async fn builtin_design_space_lists_and_serves_only_frames_of_registered_folders() {
    let home = tempfile::tempdir().unwrap();
    let design_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(design_dir.path().join("Landing")).unwrap();
    std::fs::write(
        design_dir.path().join("Landing/Hero.svg"),
        "<svg width=\"10\" height=\"10\"/>",
    )
    .unwrap();
    std::fs::write(design_dir.path().join("notes.txt"), "private").unwrap();
    let (api, state) = start_with_spaces(home.path(), Vec::new()).await;

    let (status, off) = api
        .call(Method::GET, "/api/spaces/design/files", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{off}");

    let (status, installed) = api
        .call(
            Method::POST,
            "/api/spaces/install",
            Some(json!({ "source": "builtin:design" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    assert_eq!(installed["screens"][0]["route"], "/spaces/design");
    assert!(main_functions(&state).contains(&"design_space".to_owned()));

    // The runtime home is never a design file: its turns could write there.
    let (status, refused) = api
        .call(
            Method::POST,
            "/api/spaces/design/files",
            Some(json!({ "path": home.path() })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    let (status, file) = api
        .call(
            Method::POST,
            "/api/spaces/design/files",
            Some(json!({ "path": design_dir.path(), "name": "Landing page" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{file}");
    assert_eq!(file["name"], "Landing page");
    let id = file["id"].as_str().unwrap().to_owned();
    assert_eq!(file["missionId"], format!("design-{id}"));

    // Registering the same folder again keeps its name unless a new one is given.
    let (status, again) = api
        .call(
            Method::POST,
            "/api/spaces/design/files",
            Some(json!({ "path": design_dir.path() })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["id"], file["id"]);
    assert_eq!(again["name"], "Landing page");

    let detail = api.get(&format!("/api/spaces/design/files/{id}")).await;
    assert_eq!(detail["pages"][0]["name"], "Landing");
    assert_eq!(detail["pages"][0]["frames"][0]["path"], "Landing/Hero.svg");
    assert_eq!(detail["pages"][0]["frames"][0]["kind"], "svg");

    let frame = api
        .get(&format!(
            "/api/spaces/design/files/{id}/frame?path=Landing%2FHero.svg"
        ))
        .await;
    assert!(frame["content"].as_str().unwrap().starts_with("<svg"));
    for refused in ["notes.txt", "Landing%2F..%2Fnotes.txt", "%2Fetc%2Fhosts"] {
        let (status, body) = api
            .call(
                Method::GET,
                &format!("/api/spaces/design/files/{id}/frame?path={refused}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{refused}: {body}");
    }

    let (status, deleted) = api
        .call(
            Method::DELETE,
            &format!("/api/spaces/design/files/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert!(design_dir.path().join("Landing/Hero.svg").exists());
}
