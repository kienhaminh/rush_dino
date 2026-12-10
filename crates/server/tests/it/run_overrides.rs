use crate::support;

use reqwest::{Method, StatusCode};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::json;

#[tokio::test]
async fn admitted_run_persists_override_metadata_without_changing_config() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config =
        rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![
        ProviderProfile {
            id: "offline-default".into(),
            name: "Offline Default".into(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: Some("http://127.0.0.1:9/v1".into()),
        },
        ProviderProfile {
            id: "offline-override".into(),
            name: "Offline Override".into(),
            provider_kind: Provider::Anthropic,
            auth_method: AuthMethod::OAuth,
            base_url: Some("http://127.0.0.1:9".into()),
        },
    ];
    config.chat_model_choice = Some(support::chat_on("offline-default", "gpt-6.1-terra"));
    let credentials = rushdino_common::CredentialsConfig {
        profiles: ["offline-default", "offline-override"]
            .into_iter()
            .map(|id| {
                (
                    id.to_owned(),
                    rushdino_common::config::ProfileSecrets {
                        access_token: Some("fixture-key".into()),
                        ..Default::default()
                    },
                )
            })
            .collect(),
        ..Default::default()
    };
    let app = support::build_test_app(home.path(), config, credentials).await;
    let mut server = support::signed::OwnedServer::start(app).await;
    let api = support::signed::Signed::new(server.base.clone(), "fixture");
    let before = api.get("/api/config").await;
    let run = api.post("/api/runs", json!({"conversationId":"desktop", "message":"Use the override profile", "profileId":"offline-override", "model":"override-model", "thinkingMode":"high"})).await;
    assert_eq!(run["conversationId"], "desktop");
    assert_eq!(run["provider"], "anthropic");
    assert_eq!(run["model"], "override-model");
    assert_eq!(run["fallbackProfileId"], "offline-override");
    let terminal = api.wait_terminal(run["id"].as_str().unwrap()).await;
    assert_eq!(
        terminal["state"], "failed",
        "offline provider must fail: {terminal}"
    );
    assert_eq!(api.get("/api/config").await, before);
    server.stop().await;
}

#[tokio::test]
async fn per_request_permission_policy_is_rejected_before_admission() {
    let home = tempfile::tempdir().unwrap();
    let app = support::create_test_app(home.path(), vec![], "unused").await;
    let mut server = support::signed::OwnedServer::start(app).await;
    let api = support::signed::Signed::new(server.base.clone(), "fixture");
    for (path, body) in [
        (
            "/api/chat",
            json!({"message":"hello", "permission_policy":"standard"}),
        ),
        (
            "/api/chat",
            json!({"message":"hello", "permissionPolicy":"unknown"}),
        ),
        (
            "/api/runs",
            json!({"message":"hello", "permission_policy":"standard"}),
        ),
        (
            "/api/runs",
            json!({"message":"hello", "permissionPolicy":"unknown"}),
        ),
    ] {
        let (status, _) = api.call(Method::POST, path, Some(body)).await;
        assert!(status.is_client_error(), "{path}: {status}");
    }
    let pool = support::server::open_db(home.path()).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM runtime_runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        count, 0,
        "legacy permissionPolicy payloads must not admit runs"
    );
    pool.close().await;
    server.stop().await;
}

/// Obsolete environment flags cannot disable production HTTP admission limits.
#[tokio::test]
async fn production_http_limits_survive_obsolete_test_environment() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config =
        rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let port = support::free_port();
    config.host = "127.0.0.1".into();
    config.port = port;
    config.local_clis.discover_system_paths = false;
    config.profiles = vec![ProviderProfile {
        id: "offline-openai".into(),
        name: "Offline OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some("http://127.0.0.1:9/v1".into()),
    }];
    config.chat_model_choice = Some(support::chat_on("offline-openai", "gpt-6.1-terra"));
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let secret = "production-rate-regression-secret";
    rushdino_common::CredentialsConfig {
        api_secret: Some(secret.into()),
        profiles: [(
            "offline-openai".into(),
            rushdino_common::config::ProfileSecrets {
                access_token: Some("fixture-key".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let obsolete = ["RUSHDINO_TEST", "RELAX_RATE_LIMITS"].join("_");
    let server = support::server::start_production_server_with_env(
        home.path(),
        port,
        secret,
        &[(obsolete.as_str(), "1")],
    )
    .await;
    let client = reqwest::Client::new();
    // Invalid bodies exercise the public chat limiter without starting inference.
    for attempt in 0..11 {
        let bytes = b"{}";
        let response = client
            .post(format!("{}/api/runs", server.api.base))
            .header(
                "authorization",
                server.api.authorization("POST", "/api/runs", bytes),
            )
            .header("content-type", "application/json")
            .body(bytes.as_slice())
            .send()
            .await
            .unwrap();
        if attempt < 10 {
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        } else {
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(response.headers()["retry-after"], "1");
        }
    }
    let (status, _) = server.api.call(Method::GET, "/api/runs", None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "run reads do not spend admission capacity"
    );
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let (status, _) = server
        .api
        .call(Method::POST, "/api/runs", Some(json!({})))
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "HTTP capacity recovers"
    );
    server.kill().await;
    let test_server = support::server::start_server(home.path(), port, secret).await;
    for _ in 0..11 {
        let (status, _) = test_server
            .api
            .call(Method::POST, "/api/runs", Some(json!({})))
            .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "explicit test server relaxes admission limits"
        );
    }
    test_server.kill().await;
}
