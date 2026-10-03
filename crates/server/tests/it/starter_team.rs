//! A new workspace starts with six teammates, each with the Lottie avatar the app plays. The
//! app reads them through the same API as any teammate. Evidence goes to
//! `$CARGO_TARGET_TMPDIR/starter_team.json`.
//!
//! Failure modes this guards:
//! - a new home has fewer or other teammates than the six, or one lacks its personality or tier;
//! - a seeded avatar is missing from the agent's workspace or the API cannot serve it;
//! - an existing workspace gains the team on the next start;
//! - a teammate the user removed comes back on the next start;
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
    starter_team::STARTER_TEAM,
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
    config.default_profile_id = Some("offline-ollama".to_owned());
    support::build_test_app(home, config, CredentialsConfig::default()).await
}

async fn request(app: &axum::Router, method: &str, uri: &str) -> (StatusCode, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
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
            "avatarBytes": body.len(),
        }));
    }
    assert_eq!(
        STARTER_TEAM.len(),
        6,
        "the workspace promises six starter teammates"
    );

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("starter_team.json");
    std::fs::write(&path, serde_json::to_string_pretty(&evidence).unwrap())
        .expect("write evidence");
}

#[tokio::test]
async fn an_existing_home_and_a_removed_teammate_stay_as_they_are() {
    let existing = tempfile::tempdir().expect("existing home");
    init::ensure_rushdino_dir_at(existing.path()).expect("an older workspace");
    init::ensure_app_home(existing.path()).expect("next start");
    assert!(
        !existing.path().join("agents").join("rex.md").exists(),
        "an existing workspace must not gain the starter team"
    );

    let home = tempfile::tempdir().expect("new home");
    init::ensure_app_home(home.path()).expect("first start");
    let app = app(home.path()).await;
    let (status, _) = request(&app, "DELETE", "/api/agents/rex").await;
    assert_eq!(status, StatusCode::OK);
    init::ensure_app_home(home.path()).expect("next start");
    assert!(
        !team(&app).await.iter().any(|agent| agent["id"] == "rex"),
        "a removed teammate must not come back"
    );
    let (status, _) = request(&app, "GET", "/api/agents/rex/avatar.lottie.json").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = request(
        &app,
        "GET",
        "/api/agents/software-engineer/avatar.lottie.json",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a teammate with no avatar");
}
