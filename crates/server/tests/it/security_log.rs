//! The security log over HTTP: the watch's first pass, the egress list and the chain check; the
//! sandbox's grants and the checkpoints taken before bots' runs, with their undo.
//!
//! Failure modes this guards:
//! - a running server records nothing (the watch never started);
//! - the log routes are reachable without the operator's signature;
//! - a grant cannot be seen or taken back, or a checkpoint cannot be undone, over HTTP.
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::Value;

use crate::support::{self, signed};

const SECRET: &str = "security-log-test-secret";

#[tokio::test]
async fn a_running_server_records_its_baseline_and_keeps_an_intact_chain() {
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("runtime home");
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).expect("config");
    let (app, _state) = support::build_test_app_with_state(
        home.path(),
        config,
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        },
    )
    .await;
    let server = signed::OwnedServer::start(app).await;
    let unsigned = reqwest::get(format!("{}/api/security/log", server.base))
        .await
        .expect("unsigned request");
    assert_eq!(unsigned.status(), reqwest::StatusCode::UNAUTHORIZED);

    let api = signed::Signed::new(server.base.clone(), SECRET);
    let baseline: Value = support::eventually(
        || api.get("/api/security/log?kind=watch_baseline"),
        |log| {
            log["items"]
                .as_array()
                .is_some_and(|items| items.len() == 5)
        },
    )
    .await;
    let subjects: Vec<&str> = baseline["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["subject"].as_str())
        .collect();
    for subject in [
        "config.toml",
        "credentials.toml",
        "skills",
        "bots",
        "chat roles",
    ] {
        assert!(subjects.contains(&subject), "{subject} missing: {baseline}");
    }

    let egress: Value = api.get("/api/security/egress").await;
    assert!(egress["items"].is_array(), "{egress}");
    let verify: Value = api.get("/api/security/verify").await;
    assert_eq!(verify["intact"], true, "{verify}");
    assert!(verify["rows"].as_i64().unwrap() >= 5, "{verify}");
}

fn git(cwd: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

#[tokio::test]
async fn the_operator_lists_and_removes_grants_and_undoes_a_checkpoint() {
    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("runtime home");
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).expect("config");
    let (app, state) = support::build_test_app_with_state(
        home.path(),
        config,
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        },
    )
    .await;
    let pool = state.pool();
    let server = signed::OwnedServer::start(app).await;
    let api = signed::Signed::new(server.base.clone(), SECRET);

    rushdino_common::sandbox_grants::grant(
        pool.as_ref(),
        "scout",
        rushdino_common::sandbox_grants::GrantKind::Host,
        "api.weather.example",
        rushdino_common::sandbox_grants::GrantedBy::Operator,
        "weather report",
    )
    .await
    .unwrap();
    let grants: Value = api.get("/api/security/grants?bot=scout").await;
    assert_eq!(
        grants["items"][0]["value"], "api.weather.example",
        "{grants}"
    );
    let path = "/api/security/grants?bot=scout&kind=host&value=api.weather.example";
    let (status, _) = api.call(reqwest::Method::DELETE, path, None).await;
    assert!(status.is_success(), "{status}");
    let (status, _) = api.call(reqwest::Method::DELETE, path, None).await;
    assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
    let grants: Value = api.get("/api/security/grants").await;
    assert_eq!(grants["items"], serde_json::json!([]), "{grants}");

    let repo = home.path().join("work/app");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "before\n").unwrap();
    let checkpoint = rushdino_agent::checkpoint::take(pool.as_ref(), "run-1", "scout", &repo)
        .await
        .unwrap()
        .expect("a checkpoint");
    std::fs::write(repo.join("a.txt"), "after\n").unwrap();
    std::fs::write(repo.join("b.txt"), "added\n").unwrap();
    let listed: Value = api.get("/api/security/checkpoints?bot=scout").await;
    assert_eq!(listed["items"][0]["id"], checkpoint.id.as_str(), "{listed}");
    let restored: Value = api
        .post(
            &format!("/api/security/checkpoints/{}/restore", checkpoint.id),
            serde_json::json!({}),
        )
        .await;
    assert_eq!(
        restored["removed"],
        serde_json::json!(["b.txt"]),
        "{restored}"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).unwrap(),
        "before\n"
    );
    assert!(!repo.join("b.txt").exists());
    let (status, _) = api
        .call(
            reqwest::Method::POST,
            "/api/security/checkpoints/nope/restore",
            Some(serde_json::json!({})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
}
