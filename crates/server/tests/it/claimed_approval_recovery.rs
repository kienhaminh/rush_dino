//! Recovery of a claimed approval across an actual server restart.
use std::sync::Arc;

use rushdino_agent::{
    approval_checkpoint::ApprovalCheckpointStore, system_broker::InputRequestResult, InputRequest,
};
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::json;

use crate::support;

#[tokio::test]
async fn restart_after_claimed_approval_settles_run() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "fixture".into(),
        name: "fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:1/v1".into()),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "fixture".into(),
        model: "fixture".into(),
    });
    config.host = "127.0.0.1".into();
    config.port = support::free_port();
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let secret = "claimed-recovery-test-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        profiles: [(
            "fixture".into(),
            ProfileSecrets {
                api_key: Some("fixture".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let mut server = support::server::start_server(home.path(), config.port, secret).await;
    let pool = Arc::new(support::server::open_db(home.path()).await);
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('claimed-root','assistant','awaiting_input','test','openai','fixture','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')")
        .execute(&*pool).await.unwrap();
    let store = ApprovalCheckpointStore::new(pool.clone());
    let request: InputRequest = serde_json::from_value(json!({
        "requestId":"claimed", "sessionId":"s", "conversationId":"c", "runId":"claimed-root", "createdAt":"t",
        "payload":{"spec":{"kind":"question", "title":"approval", "fields":[]}}
    })).unwrap();
    let checkpoint = json!({"run_id":"claimed-root", "react":{"started":{"0":true}}, "engine": {"messages": [], "user_msg_id": "message", "epoch_id": null, "is_telegram_group": false, "turn": "main", "session_id": "s", "conversation_id": "c", "user_input": "test", "provider_name": "openai", "model": "fixture", "thinking_level": null, "permission_task": null}});
    store.publish(&request, &checkpoint).await.unwrap();
    assert!(store
        .answer("claimed", &InputRequestResult::cancelled())
        .await
        .unwrap());
    assert!(store.claim("claimed").await.unwrap().is_some());
    store.save_chain("claimed-root", &checkpoint).await.unwrap();
    assert!(store
        .open_approvals("claimed-root")
        .await
        .unwrap()
        .is_empty());
    drop(store);
    pool.close().await;
    server.crash().await;
    let mut server = support::server::start_server(home.path(), config.port, secret).await;
    let run = server.api.get("/api/runs/claimed-root").await;
    assert!(
        matches!(
            run["snapshot"]["state"].as_str(),
            Some("completed" | "failed" | "aborted")
        ),
        "run must settle after restart: {run}"
    );
    assert!(
        run["snapshot"]["error"]
            .as_str()
            .unwrap_or_default()
            .contains("outcome is unknown"),
        "claimed outcome should be reconciled: {run}"
    );
    server.stop_for_restart().await;
    let server = support::server::start_server(home.path(), config.port, secret).await;
    let again = server.api.get("/api/runs/claimed-root").await;
    assert_eq!(
        again["snapshot"]["state"], run["snapshot"]["state"],
        "restarting again must not change settlement"
    );
    server.kill().await;
}
