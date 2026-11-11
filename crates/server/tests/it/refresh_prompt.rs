//! Applying pending prompt changes through `POST /api/conversations/:id/refresh-prompt`
//! rebinds the Epoch without clearing stored messages.
//!
//! Writes `refresh_prompt.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{
    server::write_artifact,
    signed::{serve, Signed},
};

use std::path::Path;

use axum::{routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

const SKILL: &str = "refresh-probe";
const SHORT: &str = "Refresh probe";
const LONG: &str = "Refresh probe whose description grew to signal a pending prompt change";

async fn mock_completions(Json(body): Json<Value>) -> String {
    let prompt = (body.to_string().chars().count() as u64 / 4).max(1);
    let delta =
        json!({"choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    let usage = json!({
        "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": 5, "total_tokens": prompt + 5},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn start(home: &Path) -> Signed {
    let mock =
        serve(Router::new().merge(support::responses_mock::routes(post(mock_completions)))).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.capabilities.disabled_tools = vec!["skill_search".into(), "skill_load".into()];
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mock".to_owned(),
        model: "gpt-4.1-mini".to_owned(),
    });
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    Signed::new(serve(app).await, "unused")
}

async fn upsert_skill(api: &Signed, description: &str) {
    api.post(
        "/api/skills",
        json!({"name": SKILL, "description": description, "instructions": "Probe."}),
    )
    .await;
}

#[tokio::test]
async fn refresh_prompt_rebinds_without_clearing_messages() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path()).await;

    upsert_skill(&api, SHORT).await;
    api.turn("desktop", "First turn.").await;
    let epoch_one = api.get("/api/conversations/desktop?pending=true").await["epochId"]
        .as_str()
        .expect("first epoch")
        .to_owned();
    let messages_before = api.get("/api/conversations/desktop").await["messages"]
        .as_array()
        .expect("messages")
        .len();

    upsert_skill(&api, LONG).await;
    let pending = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(pending["epochId"], epoch_one.as_str(), "{pending}");
    assert_eq!(pending["pendingChanges"], true, "{pending}");

    let refreshed = api
        .post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    assert_eq!(refreshed["status"], "refreshed", "{refreshed}");
    let epoch_two = refreshed["epochId"]
        .as_str()
        .expect("epoch after refresh")
        .to_owned();
    assert_ne!(epoch_one, epoch_two);

    let after = api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after["pendingChanges"], false, "{after}");
    assert_eq!(after["epochId"], epoch_two.as_str(), "{after}");
    let messages_after = after["messages"].as_array().expect("messages").len();
    assert_eq!(messages_before, messages_after, "refresh cleared messages");

    let unchanged = api
        .post("/api/conversations/desktop/refresh-prompt", json!({}))
        .await;
    assert_eq!(unchanged["status"], "unchanged", "{unchanged}");

    write_artifact(
        "refresh_prompt.json",
        &json!({
            "epochBefore": epoch_one,
            "epochAfter": epoch_two,
            "messagesKept": messages_before,
            "pendingCleared": !after["pendingChanges"].as_bool().unwrap_or(true),
        }),
    );
}
