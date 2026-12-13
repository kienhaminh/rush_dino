use std::sync::Arc;

use rushdino_agent::agent_message_store::{AgentMessageState, AgentMessageStore};
use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};

#[tokio::test]
async fn core_startup_and_provider_refresh_leave_background_work_pending() {
    let home = tempfile::tempdir().unwrap();
    init::ensure_rushdino_dir_at(home.path()).unwrap();
    let config_path = home.path().join("config.toml");
    let credentials_path = home.path().join("credentials.toml");
    let mut config = AppConfig::load_from_path(&config_path).unwrap();
    config.local_clis.discover_system_paths = false;
    config.save_to_path(&config_path).unwrap();
    let credentials = CredentialsConfig::default();
    credentials.save_to_path(&credentials_path).unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    let store = AgentMessageStore::new(pool.clone());
    sqlx::query("INSERT INTO dream_runs (id,trigger,status,started_at) VALUES ('stale','manual','running','2020-01-01T00:00:00Z')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let bot_mgr = rushdino_agent::AgentManager::with_pool(pool.clone(), home.path().join("agents"));
    bot_mgr
        .save_bot(&rushdino_agent::AgentTemplate {
            id: "fixture".to_owned(),
            slug: "fixture".to_owned(),
            is_main: false,
            display_name: None,
            description: "Explicit test teammate".to_owned(),
            system_prompt: "Reply briefly.".to_owned(),
            rules: None,
            icon: None,
            tools: None,
            skills: None,
            color: None,
            avatar: None,
            profile_id: None,
            model: None,
            model_tier: None,
            effort: None,
            inbox_enabled: true,
            claim_tags: None,
            temperament: None,
        })
        .await
        .unwrap();

    let fixture = bot_mgr.resolve("fixture").unwrap();
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let queued = store
        .send(
            &main_id,
            &fixture,
            "Do not dispatch at boot",
            AgentMessageState::Pending,
            None,
        )
        .await
        .unwrap();
    let (_app, state) = crate::build_app_with_state(
        Arc::new(config.clone()),
        Arc::new(credentials),
        config_path,
        credentials_path,
        pool.clone(),
    )
    .await
    .unwrap();
    // Dream recovery must wait for activation, even without a provider.
    assert_eq!(
        rushdino_agent::dreaming::runs::get(&pool, "stale")
            .await
            .unwrap()
            .status,
        "running"
    );
    assert!(state.engine_opt().is_none());
    assert!(std::fs::read_dir(home.path().join("agents"))
        .unwrap()
        .next()
        .is_none());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = listener.local_addr().unwrap();
    let provider = tokio::spawn(async move {
        axum::serve(listener, axum::Router::new().route(
            "/v1/responses",
            axum::routing::post(|| async {
                ([("content-type", "text/event-stream")],
                 "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Core ready.\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":40,\"output_tokens\":4}}}\n\n")
            }),
        )).await.unwrap();
    });
    config.profiles = vec![ProviderProfile {
        id: "fixture".into(),
        name: "fixture".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("http://{endpoint}/v1")),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "fixture".into(),
        model: "fixture".into(),
    });
    config.save_to_path(state.config_path()).unwrap();
    let mut credentials = CredentialsConfig::load_from_path(state.credentials_path()).unwrap();
    credentials.profiles.insert(
        "fixture".into(),
        ProfileSecrets {
            access_token: Some("fixture-only".into()),
            ..Default::default()
        },
    );
    credentials.save_to_path(state.credentials_path()).unwrap();
    for _ in 0..2 {
        crate::refresh_engine_provider(&state).await.unwrap();
        let engine = state.engine().unwrap();
        engine.ensure_app_conversations().await.unwrap();
        let (_, completed) = engine
            .submit_http_run_with_overrides("desktop", "desktop", "Hello", Default::default())
            .await
            .unwrap();
        let output = tokio::time::timeout(std::time::Duration::from_secs(5), completed)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(output.response.content, "Core ready.");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(
            store.get(&queued.id).await.unwrap().unwrap().state,
            AgentMessageState::Pending
        );
    }

    // Activation without a connected provider must take effect on the next engine,
    // not silently disappear with the unavailable engine.
    let connected = config.clone();
    config.profiles.clear();
    config.chat_model_choice = None;
    config.save_to_path(state.config_path()).unwrap();
    crate::refresh_engine_provider(&state).await.unwrap();
    assert!(state.engine_opt().is_none());
    let clone = state.clone();
    let (first, second) = tokio::join!(
        state.start_background_workers(),
        clone.start_background_workers()
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(
        rushdino_agent::dreaming::runs::get(&pool, "stale")
            .await
            .unwrap()
            .status,
        "interrupted"
    );
    connected.save_to_path(state.config_path()).unwrap();
    crate::refresh_engine_provider(&state).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let message = store.get(&queued.id).await.unwrap().unwrap();
            if message.state == AgentMessageState::Processed {
                break;
            }
            assert_ne!(
                message.state,
                AgentMessageState::Failed,
                "{:?}",
                message.failure_reason
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("explicit activation dispatches the queued inbox message");
    let messages = rushdino_agent::conversation::ConversationManager::new(pool)
        .display_messages(&format!("inbox-{fixture}"))
        .await
        .unwrap();
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.content == "Core ready.")
            .count(),
        1
    );
    state.engine().unwrap().stop_background_work().await;
    provider.abort();
}

#[tokio::test]
async fn startup_reconciles_processing_inbox_messages_without_pausing_bot() {
    let home = tempfile::tempdir().unwrap();
    init::ensure_rushdino_dir_at(home.path()).unwrap();
    let config_path = home.path().join("config.toml");
    let credentials_path = home.path().join("credentials.toml");
    let config = AppConfig::load_from_path(&config_path).unwrap();
    let credentials = CredentialsConfig::default();
    credentials.save_to_path(&credentials_path).unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    let store = AgentMessageStore::new(pool.clone());
    let main_id = rushdino_common::bot_identity::main_id(&pool).await.unwrap();
    let architect = uuid::Uuid::new_v4().to_string();
    let stuck = store
        .send(
            &main_id,
            &architect,
            "Web lane, build session interrupted",
            AgentMessageState::Processing,
            None,
        )
        .await
        .unwrap();

    let (_app, state) = crate::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        config_path,
        credentials_path,
        pool.clone(),
    )
    .await
    .unwrap();

    let after = store.get(&stuck.id).await.unwrap().unwrap();
    assert_eq!(after.state, AgentMessageState::Failed);
    assert_eq!(
        after.failure_reason.as_deref(),
        Some("server restarted before inbox message finished")
    );
    let blockers: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_messages \
         WHERE from_agent = ? AND to_agent = ? AND kind = 'blocker'",
    )
    .bind(&architect)
    .bind(&main_id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(blockers, 1, "Main is asked to finish the interrupted task");

    let statuses = rushdino_agent::derive_agent_statuses(
        pool.as_ref(),
        state.runtime.safety().auto_pause.as_ref(),
        &[],
        std::slice::from_ref(&architect),
    )
    .await
    .unwrap();
    let status = statuses.get(&architect).expect("architect status");
    assert_eq!(status.mood, rushdino_agent::AgentMood::Idle);
    assert_eq!(status.active_task, None);
    assert!(!status.health.paused());
    assert_eq!(status.health.consecutive_failures, 0);
}
