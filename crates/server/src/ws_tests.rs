use std::{collections::HashMap, fs};

use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_providers::types::ThinkingLevel;

use super::{
    filter_broadcast_event, filter_direct_event, parse_chat_payload, resolve_profile_override,
};

/// The app treats any `message_id` key as the saved reply's id, so a null one would make it
/// report and rate a message the server does not know.
#[test]
fn a_reply_with_no_saved_message_carries_no_message_id() {
    let frame = super::serialize_ws_event(
        rushdino_agent::engine::WsStreamEvent::AssistantMessage {
            run_id: "run-1".into(),
            conversation_id: "desktop".into(),
            message_id: None,
            content: "Hello.".into(),
            rich_content: None,
        },
        "desktop",
    );
    assert!(frame.get("message_id").is_none(), "{frame}");
    assert_eq!(frame["content"], "Hello.");
}

fn temp_credentials_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "rushdino-ws-overrides-{}.toml",
        uuid::Uuid::new_v4()
    ))
}

fn profile(id: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("https://api.openai.com/v1".to_owned()),
    }
}

#[test]
fn parse_chat_payload_accepts_plain_text() {
    let payload = parse_chat_payload("hello");

    assert_eq!(payload.message.as_deref(), Some("hello"));
    assert_eq!(payload.profile_id, None);
    assert_eq!(payload.thinking_mode, None);
}

#[test]
fn websocket_sends_full_content_only_for_selected_owned_conversation() {
    let allowed = HashMap::from([
        ("desktop".to_owned(), "desktop".to_owned()),
        ("telegram-1".to_owned(), "telegram".to_owned()),
    ]);
    let current = serde_json::json!({
        "type":"assistant_message",
        "conversation_id":"desktop",
        "content":"desktop response",
    });
    let current = filter_direct_event(current, "desktop", &allowed)
        .expect("selected conversation event is delivered");
    assert_eq!(current["source"], "desktop");
    assert_eq!(current["content"], "desktop response");

    let other = serde_json::json!({
        "type":"assistant_message",
        "conversation_id":"telegram-1",
        "content":"private channel response",
    });
    assert!(filter_direct_event(other.clone(), "desktop", &allowed).is_none());
    let activity = filter_broadcast_event(other, "desktop", &allowed)
        .expect("owned non-selected conversations report activity");
    assert_eq!(activity["type"], "conversation_activity");
    assert_eq!(activity["conversation_id"], "telegram-1");
    assert_eq!(activity["source"], "telegram");
    assert!(activity.get("content").is_none());

    let unowned = serde_json::json!({
        "type":"assistant_message",
        "conversation_id":"foreign",
        "content":"must not leak",
    });
    assert!(filter_broadcast_event(unowned, "desktop", &allowed).is_none());
}

#[tokio::test]
async fn resolve_profile_override_builds_run_specific_provider_and_model() {
    let credentials_path = temp_credentials_path();
    let config = AppConfig {
        profiles: vec![profile("primary"), profile("secondary")],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "secondary".to_owned(),
            model: "gpt-4.1-mini".to_owned(),
        }),
        ..AppConfig::default()
    };

    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "secondary".to_owned(),
        ProfileSecrets {
            api_key: Some("sk-secondary".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    credentials
        .save_to_path(&credentials_path)
        .expect("credentials should save");

    let overrides = resolve_profile_override(
        &config,
        credentials_path.as_path(),
        "secondary",
        None,
        Some(ThinkingLevel::Low),
    )
    .await
    .expect("profile override should resolve");

    assert_eq!(overrides.profile_id.as_deref(), Some("secondary"));
    assert_eq!(overrides.provider_name.as_deref(), Some("openai"));
    assert_eq!(overrides.model.as_deref(), Some("gpt-4.1-mini"));
    assert_eq!(overrides.thinking_level, Some(ThinkingLevel::Low));
    assert!(
        overrides.provider.is_some(),
        "provider override should be built"
    );

    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn resolve_profile_override_rejects_unknown_profile() {
    let credentials_path = temp_credentials_path();
    CredentialsConfig::default()
        .save_to_path(&credentials_path)
        .expect("credentials should save");

    let err = resolve_profile_override(
        &AppConfig::default(),
        credentials_path.as_path(),
        "missing",
        None,
        Some(ThinkingLevel::Medium),
    )
    .await
    .err()
    .expect("missing profile should fail");

    assert!(err.to_string().contains("does not exist"));

    let _ = fs::remove_file(credentials_path);
}
