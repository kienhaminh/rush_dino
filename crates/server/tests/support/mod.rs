//! Temp-home fixtures using production composition and real SQLx migrations.
use rushdino_common::{config::ProviderProfile, init, AppConfig, CredentialsConfig};
use std::{path::Path, sync::Arc};

pub mod dreaming;
#[cfg(target_os = "macos")]
pub mod fake_cli;
pub mod mock_provider;
pub mod responses_mock;
pub mod server;
pub mod signed;
pub mod telegram;
pub mod tool_llm;

/// Polls `probe` until `ready` holds or 5 s pass, returning the last value.
/// Trace spans are written asynchronously, so span queries need this.
pub async fn eventually<T, Fut>(mut probe: impl FnMut() -> Fut, ready: impl Fn(&T) -> bool) -> T
where
    Fut: std::future::Future<Output = T>,
{
    let mut value = probe().await;
    for _ in 0..100 {
        if ready(&value) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        value = probe().await;
    }
    value
}

/// The text of a provider request message: its string content or its text parts joined.
pub fn text_of(message: &serde_json::Value) -> String {
    match &message["content"] {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

pub fn is_runtime_context(message: &serde_json::Value) -> bool {
    let content = &message["content"];
    let text = content.as_str().or_else(|| {
        content
            .as_array()
            .filter(|blocks| blocks.len() == 1)
            .and_then(|blocks| blocks[0]["text"].as_str())
    });
    message["role"] == "user"
        && text.is_some_and(|text| text.starts_with("[runtime context — ephemeral]"))
}

/// An app over `profiles`, with Main chat running `model` on the first of them.
pub async fn create_test_app(
    home: &Path,
    profiles: Vec<ProviderProfile>,
    model: &str,
) -> axum::Router {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");
    let mut config =
        AppConfig::load_from_path(&home.join("config.toml")).expect("load default config");
    config.chat_model_choice = profiles.first().map(|profile| chat_on(&profile.id, model));
    let mut credentials = CredentialsConfig::default();
    for profile in &profiles {
        credentials.profiles.insert(
            profile.id.clone(),
            rushdino_common::config::ProfileSecrets {
                api_key: Some("fixture-key".to_owned()),
                ..Default::default()
            },
        );
    }
    config.profiles = profiles;
    build_test_app(home, config, credentials).await
}

/// Picks `model` on `profile_id` for Main chat through the API; the first pick starts the engine.
pub async fn pick_chat_model(client: &reqwest::Client, base: &str, profile_id: &str, model: &str) {
    client
        .patch(format!("{base}/api/config"))
        .json(&serde_json::json!({"chat_model_choice": {"profile_id": profile_id, "model": model}}))
        .send()
        .await
        .expect("pick chat model")
        .error_for_status()
        .expect("chat model picked");
}

/// Main chat's choice of `model` on the profile `profile_id`.
pub fn chat_on(profile_id: &str, model: &str) -> rushdino_common::config::ChatModelChoice {
    rushdino_common::config::ChatModelChoice {
        profile_id: profile_id.to_owned(),
        model: model.to_owned(),
    }
}

/// Caller supplies only fixture credentials. This helper never loads user auth.
/// Startup itself does not perform inference; tests choose offline providers.
pub async fn build_test_app_with_state(
    home: &Path,
    mut config: AppConfig,
    credentials: CredentialsConfig,
) -> (axum::Router, rushdino_server::AppState) {
    // Scripted providers answer requests in order; an extra acknowledgement call would shift them.
    config.agent.acknowledge_tool_work = false;
    build_configured_test_app(home, config, credentials).await
}

/// Fresh homes get independent copies of a fully migrated empty database snapshot.
/// Existing homes and every copied migration history still pass the production migrator.
async fn test_pool(home: &Path) -> sqlx::SqlitePool {
    rushdino_common::test_db::file_pool(&home.join("data.db"))
        .await
        .expect("test pool")
}

/// Like `build_test_app_with_state`, keeping every setting of `config`.
pub async fn build_configured_test_app(
    home: &Path,
    config: AppConfig,
    credentials: CredentialsConfig,
) -> (axum::Router, rushdino_server::AppState) {
    build_test_app_from(home, config, credentials).await
}

/// Seeds a peer bot row directly in SQLite `bots` for tests.
async fn seed_bot(
    pool: Arc<sqlx::SqlitePool>,
    home: &Path,
    template: rushdino_agent::AgentTemplate,
) {
    let manager = rushdino_agent::AgentManager::with_pool(pool, home.join("agents"));
    manager.save_bot(&template).await.expect("seed bot in db");
}

/// Opens `home/data.db`, applies migrations if needed, and persists a bot in `bots`.
pub async fn seed_bot_at_home(home: &Path, template: rushdino_agent::AgentTemplate) {
    let pool = Arc::new(test_pool(home).await);
    seed_bot(pool.clone(), home, template).await;
    pool.close().await;
}

/// Builds a minimal [`AgentTemplate`] for test fixtures.
pub fn bot_template(
    name: &str,
    description: &str,
    system_prompt: &str,
) -> rushdino_agent::AgentTemplate {
    rushdino_agent::AgentTemplate {
        id: name.to_owned(),
        slug: name.to_owned(),
        is_main: false,
        display_name: None,
        description: description.to_owned(),
        system_prompt: system_prompt.to_owned(),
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
    }
}

async fn build_test_app_from(
    home: &Path,
    mut config: AppConfig,
    credentials: CredentialsConfig,
) -> (axum::Router, rushdino_server::AppState) {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");
    config.data_dir = home.to_path_buf();
    if config.local_clis.bin_dirs.is_empty() && config.local_clis.home.is_none() {
        config.local_clis.discover_system_paths = false;
    }
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    config.save_to_path(&config_path).expect("save config");
    credentials
        .save_to_path(&credentials_path)
        .expect("save fixture credentials");
    let pool = Arc::new(test_pool(home).await);
    seed_bot(
        pool.clone(),
        home,
        bot_template(
            "software-engineer",
            "Offline smoke agent",
            "You are the offline smoke-test agent.",
        ),
    )
    .await;
    let brings_secret = credentials
        .api_secret()
        .is_some_and(|secret| !generated_secrets().contains(secret));
    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        config_path,
        credentials_path,
        pool,
    )
    .await
    .expect("build app");
    state
        .start_background_workers()
        .await
        .expect("activate background workers");
    // Sign-ins started by tests listen on a port of their own, never the provider's.
    state.set_oauth_callback_port_for_tests(free_port());
    // A test that brings its own API secret signs its own requests; any other test (one that
    // reloads the secret the server wrote for it included) is the operator on every request that
    // carries no caller token or task credential (ADR 0063).
    let app = if brings_secret {
        app
    } else {
        if let Some(secret) = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
            .ok()
            .and_then(|written| written.api_secret().map(str::to_owned))
        {
            generated_secrets().insert(secret);
        }
        signed::sign_as_operator(app, state.hmac_secret_for_tests().to_vec())
    };
    (app, state)
}

/// The API secrets servers wrote for tests that brought none.
fn generated_secrets() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static SECRETS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    SECRETS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A localhost port nothing listens on right now.
/// A port nothing listens on yet. Tests run in parallel and the OS can hand a just-released
/// port out again, so a port is never returned twice in one test process.
pub fn free_port() -> u16 {
    static HANDED_OUT: std::sync::Mutex<std::collections::BTreeSet<u16>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("find a free port")
            .port();
        if HANDED_OUT.lock().expect("ports").insert(port) {
            return port;
        }
    }
}

pub async fn build_test_app_with_openrouter_oauth_endpoint(
    home: &Path,
    config: AppConfig,
    credentials: CredentialsConfig,
    endpoint: &str,
) -> (axum::Router, rushdino_server::AppState) {
    let (app, state) = build_test_app_with_state(home, config, credentials).await;
    state
        .set_openrouter_oauth_endpoint_for_tests(endpoint)
        .await;
    (app, state)
}

pub async fn build_test_app(
    home: &Path,
    config: AppConfig,
    credentials: CredentialsConfig,
) -> axum::Router {
    let (app, _) = build_test_app_with_state(home, config, credentials).await;
    app
}
