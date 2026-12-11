//! An OpenAI API key, from a profile, a custom endpoint or `OPENAI_API_KEY`, never becomes the
//! automatic Main provider: OpenAI connects only by subscription sign-in.
use crate::support;

use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::net::TcpListener;

const API_SECRET: &str = "background-model-choice-secret";

#[tokio::test]
async fn openai_api_keys_do_not_make_main_ready() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let config = AppConfig {
        host: "127.0.0.1".into(),
        port,
        data_dir: home.path().to_path_buf(),
        db_path: home.path().join("data.db"),
        profiles: vec![ProviderProfile {
            id: "custom".into(),
            name: "Custom".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some("https://proxy.example/v1".into()),
        }],
        ..AppConfig::default()
    };
    let mut config = config;
    // A Codex or Claude CLI installed on the machine would make Main ready on its own.
    config.local_clis.discover_system_paths = false;
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let mut credentials = CredentialsConfig {
        api_secret: Some(API_SECRET.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "custom".into(),
        ProfileSecrets {
            api_key: Some("custom-key".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    let server = support::server::start_server_with_env(
        home.path(),
        port,
        API_SECRET,
        &[("OPENAI_API_KEY", "sk-env-key")],
    )
    .await;
    let health = reqwest::get(format!("{}/healthz", server.api.base))
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(health["chat_ready"], false, "{health}");
    support::server::write_artifact("background_model_choice.json", &json!({"health": health}));
}
