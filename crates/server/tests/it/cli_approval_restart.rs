//! An agent's CLI call survives a server restart while its process start awaits approval.
use crate::support::{
    server::{start_server_without_shell_fence, wait_until, write_artifact},
    tool_llm::serve_llm,
};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

#[tokio::test]
async fn cli_process_approval_resumes_shell_after_restart() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let (_llm, llm_server) = serve_llm().await;
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "recorded".into(),
        name: "recorded".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.agent.acknowledge_tool_work = false;
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "recorded".into(),
        model: "gpt-6.1-terra".into(),
    });
    config.knowledge_graph.enabled = false;
    config.db_path = home.path().join("custom-state.sqlite");
    config.host = "127.0.0.1".into();
    config.port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    let secret = "cli-approval-restart-test";
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();

    let cli_dir = std::path::Path::new(env!("CARGO_BIN_EXE_rushdino-server"))
        .parent()
        .unwrap();
    let cli = cli_dir.join("rushdino");
    assert!(
        cli.is_file(),
        "build the CLI before running this test: {}",
        cli.display()
    );
    let path = format!(
        "{}:{}",
        cli_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let env = [("PATH", path.as_str())];
    let effects = home.path().join("effects.txt");
    let background = home.path().join("background.txt");
    let shell_quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
    let effects = shell_quote(effects.to_str().unwrap());
    let background = shell_quote(background.to_str().unwrap());
    let command = format!(
        "printf 'prefix\\n' >> {effects}; rushdino process start --name restart-test -- sh -c {}; printf 'suffix\\n' >> {effects}",
        shell_quote(&format!("printf 'started\\n' >> {background}"))
    );
    let mut server = start_server_without_shell_fence(home.path(), config.port, secret, &env).await;
    let (status, run) = server.api.call(Method::POST, "/api/runs", Some(json!({
        "conversationId":"desktop", "message":json!({"tool":"bash","args":{"command":command}}).to_string(),
        "profileId":"recorded", "model":"gpt-6.1-terra"
    }))).await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().unwrap().to_owned();
    let outer: Value = wait_until("outer shell approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .first()
            .cloned()
    })
    .await;
    let outer_id = outer["requestId"].as_str().unwrap();
    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{outer_id}"),
            Some(json!({"status":"submitted","values":{"decision":"allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    let inner: Value = wait_until("CLI process approval", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|request| request["requestId"] != outer_id)
            .cloned()
    })
    .await;
    assert!(
        inner["payload"]["spec"]["description"]
            .as_str()
            .unwrap_or_default()
            .contains("started"),
        "{inner}"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join("effects.txt")).unwrap(),
        "prefix\n"
    );
    assert!(!home.path().join("background.txt").exists());
    server.crash().await;
    let mut server = start_server_without_shell_fence(home.path(), config.port, secret, &env).await;
    let inner_id = inner["requestId"].as_str().unwrap();
    let restored: Value = wait_until("restored CLI process approval", || async {
        let run = server.api.get(&format!("/api/runs/{id}")).await;
        assert_ne!(run["snapshot"]["state"], "failed", "{run}");
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|request| request["requestId"] == inner_id)
            .cloned()
    })
    .await;
    server.stop_for_restart().await;
    let server = start_server_without_shell_fence(home.path(), config.port, secret, &env).await;
    wait_until("CLI approval after graceful restart", || async {
        server.api.get("/api/input-requests").await["items"]
            .as_array()?
            .iter()
            .find(|request| request["requestId"] == inner_id)
            .cloned()
    })
    .await;
    let (status, answer) = server
        .api
        .call(
            Method::POST,
            &format!("/api/input-requests/{inner_id}"),
            Some(json!({"status":"submitted","values":{"decision":"allow"}})),
        )
        .await;
    assert!(status.is_success(), "{answer}");
    let done = wait_until("parent run to finish", || async {
        let run = server.api.get(&format!("/api/runs/{id}")).await;
        assert_ne!(run["snapshot"]["state"], "failed", "{run}");
        (run["snapshot"]["state"] == "completed").then_some(run)
    })
    .await;
    wait_until("background command to run", || async {
        home.path().join("background.txt").exists().then_some(())
    })
    .await;
    assert_eq!(
        std::fs::read_to_string(home.path().join("effects.txt")).unwrap(),
        "prefix\nsuffix\n"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join("background.txt")).unwrap(),
        "started\n"
    );
    write_artifact(
        "cli_approval_restart.json",
        &json!({"run":done,"approval":restored}),
    );
}
