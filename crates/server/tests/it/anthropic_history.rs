//! Explicit live subscription probe through HTTP admission, the agent and stored history.
use std::{path::Path, time::Duration};

use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support;

#[tokio::test]
#[ignore = "live Claude subscription: two read-tool turns; requires an unexpired RushDino login"]
async fn live_claude_subscription_replays_tool_history() {
    let source_home = dirs::home_dir().unwrap().join(".rushdino");
    let source = CredentialsConfig::load_from_path(&source_home.join("credentials.toml")).unwrap();
    let config = AppConfig::load_from_path(&source_home.join("config.toml")).unwrap();
    let profile = config
        .profiles
        .iter()
        .find(|profile| {
            profile.provider_kind == Provider::Anthropic && profile.auth_method == AuthMethod::OAuth
        })
        .expect("connect Claude subscription in Settings first")
        .clone();
    let secrets = source.profiles.get(&profile.id).expect("Claude login");
    assert!(
        secrets
            .token_expires_at
            .is_some_and(|expiry| expiry > rushdino_common::time::unix_secs() as i64 + 900),
        "Refresh Claude in the source home first; this test never copies or rotates refresh tokens"
    );
    let home = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        profiles: vec![
            ProviderProfile {
                id: "offline".into(),
                name: "Offline bootstrap".into(),
                provider_kind: Provider::OpenAI,
                auth_method: AuthMethod::OAuth,
                base_url: Some("http://127.0.0.1:1/v1".into()),
            },
            profile.clone(),
        ],
        chat_model_choice: Some(support::chat_on("offline", "fixture")),
        ..Default::default()
    };
    config.agent.tool_evaluation = false;
    config.agent.jev = false;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline".into(),
        ProfileSecrets {
            access_token: Some("fixture-key".into()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        profile.id.clone(),
        ProfileSecrets {
            access_token: secrets.access_token.clone(),
            token_expires_at: secrets.token_expires_at,
            ..Default::default()
        },
    );
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let base = support::signed::serve(app).await;
    let model =
        std::env::var("RUSHDINO_CLAUDE_LIVE_MODEL").unwrap_or_else(|_| "claude-sonnet-5-5".into());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(240))
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let mut turns = Vec::new();
    let artifact = Path::new(env!("CARGO_TARGET_TMPDIR")).join("claude_subscription_live.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    for index in 0..2 {
        let marker = format!("probe-{}", uuid::Uuid::new_v4().simple());
        let path = home.path().join(format!("probe-{index}.txt"));
        std::fs::write(&path, format!("Verification marker: {marker}\n")).unwrap();
        let response = client.post(format!("{base}/api/chat")).json(&json!({
            "message":format!("First calculate (7483 * 2917 + 19271) modulo 997 mentally, without running code. Then read the file {} using the read tool and report the calculation result and its verification marker. This is a small read-only check; do it yourself without delegating or shell commands.",path.display()),
            "conversation_id":"desktop","profile_id":profile.id,"model":model,"thinking_mode":"high"
        })).send().await.unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        let messages = state
            .engine()
            .unwrap()
            .get_conversation_messages("desktop")
            .await
            .unwrap();
        let native_count = messages
            .iter()
            .filter(|message| message.anthropic_content.is_some())
            .count();
        let signed_count = messages
            .iter()
            .filter_map(|message| message.anthropic_content.as_ref())
            .flatten()
            .filter(|block| {
                block["signature"]
                    .as_str()
                    .is_some_and(|value| !value.is_empty())
                    || block["type"] == "redacted_thinking"
            })
            .count();
        let used_read = messages
            .iter()
            .filter_map(|message| message.tool_calls.as_ref())
            .flatten()
            .any(|call| {
                call.name == "read"
                    && call
                        .arguments
                        .to_string()
                        .contains(&format!("probe-{index}.txt"))
            });
        let delivered = body["content"]
            .as_str()
            .is_some_and(|text| text.contains(&marker));
        turns.push(json!({"turn":index+1,"httpStatus":status.as_u16(),"completed":body["status"]=="completed",
            "readToolExecuted":used_read,"markerDelivered":delivered,"nativeMessages":native_count,"signedOrRedactedBlocks":signed_count,
            "error":body.get("error")}));
        std::fs::write(&artifact,serde_json::to_vec_pretty(&json!({"model":model,"transport":"Claude subscription OAuth",
            "turns":turns,"elapsedSeconds":started.elapsed().as_secs_f64(),"thinkingEffort":"high","refreshTokenCopied":false})).unwrap()).unwrap();
        assert!(status.is_success(), "{status}: {body}");
        assert!(
            used_read && delivered,
            "read tool and delivered marker required: {}",
            turns.last().unwrap()
        );
        assert!(
            native_count > 0,
            "provider blocks must persist through HTTP run completion"
        );
    }
}
