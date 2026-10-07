//! A workspace with no teammates starts with six dinosaurs, and every Project's PM is Rex; each
//! has the Lottie avatar the app plays, read through the same API as any teammate. Evidence goes
//! to `$CARGO_TARGET_TMPDIR/starter_team.json`.
//!
//! Failure modes this guards:
//! - a new home has fewer or other teammates than the six, or one lacks its personality or tier;
//! - a seeded avatar is missing from the agent's workspace or the API cannot serve it;
//! - a workspace that already has a teammate gains the team on the next start;
//! - a teammate the user removed comes back on the next start;
//! - a workspace whose teammates were all removed stays without a team;
//! - a Project PM is not Rex, or plays no avatar or another one than Rex's;
//! - a PM whose definition or avatar went missing stays without it after a restart;
//! - a teammate without an avatar answers with an empty file instead of 404.
use crate::support;

use std::path::Path;

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    init,
    starter_team::{PROJECT_MANAGER, STARTER_TEAM},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn app(home: &Path) -> axum::Router {
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "llama3.2".to_owned(),
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    }];
    let app = support::build_test_app(home, config, CredentialsConfig::default()).await;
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
        assert!(home
            .path()
            .join("agents")
            .join(starter.name)
            .join("avatars")
            .join(format!("{}.svg", starter.name))
            .exists());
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
        "Rex is a shared Project manager"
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
async fn every_project_pm_is_rex_with_rex_avatar() {
    let home = tempfile::tempdir().expect("home");
    init::ensure_app_home(home.path()).expect("prepare home");
    let app = app(home.path()).await;
    let (status, body) = send(
        &app,
        "POST",
        "/api/projects",
        Some(json!({"name": "Dino Garden"})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&body)
    );
    let project: Value = serde_json::from_slice(&body).expect("project json");
    let project_id = project["id"].as_str().expect("project id").to_owned();
    let (status, body) = request(&app, "POST", &format!("/api/projects/{project_id}/pm")).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let pm_id = serde_json::from_slice::<Value>(&body).expect("pm json")["agentId"]
        .as_str()
        .expect("pm id")
        .to_owned();

    assert_eq!(pm_id, "rex", "Projects use the shared PM definition");
    let before = team(&app).await.len();
    let (status, second) = send(
        &app,
        "POST",
        "/api/projects",
        Some(json!({"name":"Second garden"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let second: Value = serde_json::from_slice(&second).unwrap();
    let (_, second_pm) = request(
        &app,
        "POST",
        &format!("/api/projects/{}/pm", second["id"].as_str().unwrap()),
    )
    .await;
    let second_pm: Value = serde_json::from_slice(&second_pm).unwrap();
    assert_eq!(second_pm["agentId"], "rex");
    assert_eq!(
        team(&app).await.len(),
        before,
        "adding a Project must not create an agent"
    );

    let pm = team(&app)
        .await
        .into_iter()
        .find(|agent| agent["id"] == pm_id.as_str())
        .unwrap_or_else(|| panic!("{pm_id} is not listed"));
    assert_eq!(pm["temperament"], PROJECT_MANAGER.temperament);
    let definition =
        std::fs::read_to_string(home.path().join("agents").join(format!("{pm_id}.md")))
            .expect("the PM definition");
    assert!(definition.contains("You are Rex"), "{definition}");

    let avatar = format!("/api/agents/{pm_id}/avatar.lottie.json");
    let (status, served) = request(&app, "GET", &avatar).await;
    assert_eq!(status, StatusCode::OK, "the PM plays an avatar");
    assert_eq!(
        served,
        PROJECT_MANAGER.lottie.as_bytes(),
        "the PM plays Rex"
    );

    let (status, _) = request(&app, "DELETE", &format!("/api/projects/{project_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(team(&app).await.iter().any(|agent| agent["id"] == "rex"));
    let (status, _) = request(
        &app,
        "POST",
        &format!("/api/projects/{}/pm", second["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "deleting one Project retains the other's shared PM"
    );

    std::fs::remove_file(home.path().join("agents").join(format!("{pm_id}.md")))
        .expect("lose the PM definition");
    std::fs::remove_dir_all(home.path().join("agents").join(&pm_id)).expect("lose its avatar");
    let restarted = self::app(home.path()).await;
    let (status, _) = request(&restarted, "GET", &avatar).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a restart respects a removed shared definition"
    );
    assert!(!team(&restarted)
        .await
        .iter()
        .any(|agent| agent["id"] == pm_id.as_str()));

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("starter_team_pm.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "project": project_id, "pm": pm_id, "temperament": pm["temperament"],
            "avatarBytes": served.len(), "removedDefinitionStayedAbsent": true,
        }))
        .unwrap(),
    )
    .expect("write evidence");
}
