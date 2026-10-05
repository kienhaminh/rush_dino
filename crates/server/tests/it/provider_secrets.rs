//! Failure cases: a deleted profile's key keeps a provider connected; an OpenRouter key is
//! sent to OpenAI because it starts with `sk-`.
use std::collections::HashMap;

use rushdino_common::{
    config::{AuthMethod, BackgroundModel, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{self, server::write_artifact, signed::serve};

fn key(api_key: &str) -> ProfileSecrets {
    ProfileSecrets {
        api_key: Some(api_key.into()),
        ..Default::default()
    }
}

async fn get(base: &str, path: &str) -> Value {
    reqwest::get(format!("{base}{path}"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn provider_secrets_come_only_from_profiles_of_that_provider() {
    let orphan_home = tempfile::tempdir().unwrap();
    let orphan = serve(
        support::build_test_app(
            orphan_home.path(),
            AppConfig::default(),
            CredentialsConfig {
                profiles: HashMap::from([("deleted".into(), key("sk-proj-deleted-profile"))]),
                ..Default::default()
            },
        )
        .await,
    )
    .await;
    let orphan_profiles = get(&orphan, "/api/profiles").await;
    let orphan_health = get(&orphan, "/healthz").await;
    assert_eq!(orphan_profiles, json!([]));
    assert_eq!(orphan_health["chat_ready"], false);

    let router_home = tempfile::tempdir().unwrap();
    let router_config = AppConfig {
        profiles: vec![ProviderProfile {
            id: "router".into(),
            name: "OpenRouter".into(),
            provider_kind: Provider::OpenRouter,
            auth_method: AuthMethod::ApiKey,
            default_model: "openrouter/auto".into(),
            base_url: None,
        }],
        background_model: Some(BackgroundModel::new(
            "openai",
            AppConfig::default().openai.model,
        )),
        ..AppConfig::default()
    };
    let router = serve(
        support::build_test_app(
            router_home.path(),
            router_config,
            CredentialsConfig {
                profiles: HashMap::from([("router".into(), key("sk-or-v1-router-key"))]),
                ..Default::default()
            },
        )
        .await,
    )
    .await;
    let router_health = get(&router, "/healthz").await;
    assert_eq!(router_health["provider"], "openrouter", "{router_health}");
    assert_eq!(router_health["effective_profile_id"], "router");

    write_artifact(
        "provider_secrets.json",
        &json!({
            "deletedProfile": {"profiles": orphan_profiles, "health": orphan_health},
            "openRouterKey": {"health": router_health},
        }),
    );
}
