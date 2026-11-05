//! A workspace with no teammates starts with six dinosaurs, without permanent Project PM assignments; each
//! has the Lottie avatar the app plays, read through the same API as any teammate. Evidence goes
//! to `$CARGO_TARGET_TMPDIR/starter_team.json`.
//!
//! Failure modes this guards:
//! - a new home has fewer or other teammates than the six, or one lacks its personality or tier;
//! - a seeded avatar is missing from the agent's workspace or the API cannot serve it;
//! - a workspace that already has a teammate gains the team on the next start;
//! - a teammate the user removed comes back on the next start;
//! - a workspace whose teammates were all removed stays without a team;
//! - creating or deleting a Project changes the shared team or assigns a permanent PM;
//! - startup recreates a PM assignment after it was removed;
//! - a teammate without an avatar answers with an empty file instead of 404.
use crate::support;

use std::path::Path;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init,
    starter_team::{PROJECT_MANAGER, STARTER_TEAM},
};
use serde_json::{Value, json};
use tower::util::ServiceExt;

async fn app(home: &Path) -> axum::Router {
    let mock = crate::support::signed::serve(
        axum::Router::new().merge(crate::support::responses_mock::routes(
            axum::routing::post(|axum::Json(_body): axum::Json<Value>| async {
                let chunk = json!({"choices":[{"index":0,"delta":{"content":"Queued."},"finish_reason":"stop"}]});
                format!("data: {chunk}\n\ndata: [DONE]\n\n")
            }),
        )),
    ).await;
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "OpenAI test mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "offline-ollama".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
    });
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline-ollama".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    std::fs::remove_file(home.join("agents/software-engineer.md"))
        .expect("remove the unrelated Workflow smoke fixture");
    app
}

async fn request(app: &axum::Router, method: &str, uri: &str) -> (StatusCode, Vec<u8>) {
    send(app, method, uri, None).await
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read body");
    (status, bytes.to_vec())
}

async fn team(app: &axum::Router) -> Vec<Value> {
    let (status, body) = request(app, "GET", "/api/agents").await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice::<Value>(&body).expect("json")["items"]
        .as_array()
        .expect("items")
        .clone()
}

#[tokio::test]
async fn a_new_home_starts_with_six_teammates_and_their_avatars() {
    let home = tempfile::tempdir().expect("home");
    init::ensure_app_home(home.path()).expect("prepare home");
    let app = app(home.path()).await;
    let listed = team(&app).await;
    assert_eq!(
        listed.len(),
        6,
        "new workspaces have exactly six named agents"
    );

    let missions = [
        ("rex", "PM"),
        ("ankylo", "Code"),
        ("bronto", "Planning"),
        ("parasaur", "Writing"),
        ("stego", "Research"),
        ("triceratops", "Review"),
    ];
    for (id, mission) in missions {
        let agent = listed
            .iter()
            .find(|agent| agent["id"] == id)
            .expect("starter member");
        assert_eq!(agent["claimTags"], mission, "{id} mission tag");
        let (status, body) = send(
            &app,
            "POST",
            &format!("/api/agents/{id}/handoff"),
            Some(json!({"from":"operator", "to":id, "message":"Starter team admission check"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let handed_off: Value = serde_json::from_slice(&body).expect("handoff JSON");
        assert_eq!(
            handed_off["state"], "pending",
            "{id} must queue assigned work rather than silently mark it processed"
        );
    }
    let mut evidence = Vec::new();
    for starter in &STARTER_TEAM {
        let agent = listed
            .iter()
            .find(|agent| agent["id"] == starter.name)
            .unwrap_or_else(|| panic!("{} is missing from {listed:?}", starter.name));
        assert_eq!(
            agent["temperament"], starter.temperament,
            "{}",
            starter.name
        );
        assert_eq!(agent["modelTier"], "balanced", "{}", starter.name);
        assert_eq!(
            agent["description"], starter.description,
            "{}",
            starter.name
        );

        let (status, body) = request(
            &app,
            "GET",
            &format!("/api/agents/{}/avatar.lottie.json", starter.name),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{} avatar", starter.name);
        let lottie: Value = serde_json::from_slice(&body).expect("the avatar is Lottie JSON");
        assert_eq!(lottie["fr"], 24, "{}", starter.name);
        assert!(lottie["layers"].as_array().is_some_and(|l| !l.is_empty()));
        assert!(
            home.path()
                .join("agents")
                .join(starter.name)
                .join("avatars")
                .join(format!("{}.svg", starter.name))
                .exists()
        );
        evidence.push(json!({
            "agent": starter.name,
            "temperament": starter.temperament,
            "tools": agent["tools"],
            "mission": agent["claimTags"],
            "avatarBytes": body.len(),
        }));
    }
    assert_eq!(
        STARTER_TEAM.len(),
        6,
        "the workspace promises six shared starter agents"
    );
    assert!(
        listed
            .iter()
            .any(|agent| agent["id"] == PROJECT_MANAGER.name),
        "Rex is a shared coordination specialist"
    );

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("starter_team.json");
    std::fs::write(&path, serde_json::to_string_pretty(&evidence).unwrap())
        .expect("write evidence");
}

#[tokio::test]
async fn an_existing_home_and_a_removed_teammate_stay_as_they_are() {
    let existing = tempfile::tempdir().expect("existing home");
    init::ensure_rushdino_dir_at(existing.path()).expect("an older workspace");
    std::fs::write(
        existing.path().join("agents").join("growth-raptor.md"),
        "---\nname: growth-raptor\ndescription: Grows sales\n---\n\nGrow sales.\n",
    )
    .expect("a teammate the user made");
    init::ensure_app_home(existing.path()).expect("next start");
    assert!(
        !existing.path().join("agents").join("stego.md").exists(),
        "a workspace with a teammate must not gain the starter team"
    );

    let emptied = tempfile::tempdir().expect("emptied home");
    init::ensure_app_home(emptied.path()).expect("first start");
    for starter in &STARTER_TEAM {
        std::fs::remove_file(
            emptied
                .path()
                .join("agents")
                .join(format!("{}.md", starter.name)),
        )
        .expect("remove a teammate");
        std::fs::remove_dir_all(emptied.path().join("agents").join(starter.name))
            .expect("remove its workspace");
    }
    init::ensure_app_home(emptied.path()).expect("next start");
    for starter in &STARTER_TEAM {
        assert!(
            emptied
                .path()
                .join("agents")
                .join(starter.name)
                .join("avatars")
                .join(format!("{}.lottie.json", starter.name))
                .exists(),
            "a workspace left with no teammates gets {} back",
            starter.name
        );
    }

    let home = tempfile::tempdir().expect("new home");
    init::ensure_app_home(home.path()).expect("first start");
    let app = app(home.path()).await;
    let (status, _) = request(&app, "DELETE", "/api/agents/stego").await;
    assert_eq!(status, StatusCode::OK);
    init::ensure_app_home(home.path()).expect("next start");
    assert!(
        !team(&app).await.iter().any(|agent| agent["id"] == "stego"),
        "a removed teammate must not come back"
    );
    let (status, _) = request(&app, "GET", "/api/agents/stego/avatar.lottie.json").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = request(
        &app,
        "GET",
        "/api/agents/software-engineer/avatar.lottie.json",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a teammate with no avatar");
}

#[tokio::test]
async fn creating_projects_keeps_the_shared_team_without_pm_assignments() {
    let home = tempfile::tempdir().expect("new home");
    init::ensure_app_home(home.path()).expect("first start");
    let rex_path = home.path().join("agents/rex.md");
    std::fs::write(&rex_path, include_str!("../fixtures/legacy-rex.md")).unwrap();
    let app = app(home.path()).await;
    let before = team(&app).await;
    let rex = before.iter().find(|agent| agent["id"] == "rex").unwrap();
    assert!(
        !rex["tools"]
            .as_str()
            .unwrap()
            .split(',')
            .any(|tool| matches!(tool.trim(), "agent_team" | "delegate" | "workflow")),
        "legacy Rex could not be delegated as a coordination specialist: {rex}"
    );
    let mut projects = Vec::new();
    for name in ["Alpha", "Beta"] {
        let (status, bytes) = send(&app, "POST", "/api/projects", Some(json!({"name":name}))).await;
        assert_eq!(status, StatusCode::CREATED);
        let project: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            project["pmAgentId"].is_null(),
            "creation assigned a permanent PM: {project}"
        );
        assert!(project["pmSessionId"].is_null());
        projects.push(project);
    }
    assert_eq!(
        team(&app).await,
        before,
        "Project creation changed the shared team"
    );
    let id = projects[0]["id"].as_str().unwrap();
    let (status, _) = request(&app, "POST", &format!("/api/projects/{id}/pm")).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "obsolete PM setup is still exposed"
    );
    let (status, _) = request(&app, "DELETE", &format!("/api/projects/{id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        team(&app).await,
        before,
        "deleting a Project removed a shared teammate"
    );
    let customized = std::fs::read_to_string(&rex_path).unwrap().replace(
        "and its coordination specialist",
        "and its custom coordinator",
    );
    std::fs::write(&rex_path, &customized).unwrap();
    let restarted = self::app(home.path()).await;
    assert_eq!(
        std::fs::read_to_string(&rex_path).unwrap(),
        customized,
        "startup replaced custom Rex instructions"
    );
    assert_eq!(
        team(&restarted).await,
        before,
        "startup assigned a Project PM"
    );
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("starter_team_projects.json");
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json!({
            "projects":projects, "teamUnchangedAfterCreateDeleteRestart":true,
            "pmSetupEndpointRemoved":true,
        }))
        .unwrap(),
    )
    .expect("write evidence");
}
