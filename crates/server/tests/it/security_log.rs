//! The security log over HTTP: the watch's first pass, the egress list and the chain check.
//!
//! Failure modes this guards:
//! - a running server records nothing (the watch never started);
//! - the log routes are reachable without the operator's signature.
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
