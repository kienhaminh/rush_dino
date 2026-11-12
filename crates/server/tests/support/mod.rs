//! Temp-home fixtures using production composition and real SQLx migrations.
use rushdino_common::{config::ProviderProfile, db, init, AppConfig, CredentialsConfig};
use std::{path::Path, sync::Arc};

pub mod dreaming;
#[cfg(target_os = "macos")]
pub mod fake_cli;
pub mod legacy_pm;
pub mod mock_provider;
pub mod project_evidence;
pub mod responses_mock;
pub mod server;
pub mod shell_run;
pub mod signed;
pub mod spec_flow;
pub mod tool_llm;
pub mod two_part_workflow;

/// A caller token for `caller`, issued by the server's registry as it is for that agent's shell
/// command (ADR 0061); it works until the returned handle drops.
pub fn caller_token(
    state: &rushdino_server::AppState,
    caller: rushdino_agent::caller::Caller,
) -> rushdino_agent::caller_tokens::CallerToken {
    state
        .runtime
        .caller_tokens()
        .issue(caller, std::time::Duration::from_secs(600))
}

/// The Supervisor helper that runs scripts and processes in these tests: on
/// macOS the signed production helper built next to the test binary
/// (`cargo build -p rushdino-supervisor`); on Linux the unconfined test
/// helper this test build carries (ADR 0062).
pub fn supervisor_helper() -> std::path::PathBuf {
    let path = if cfg!(target_os = "linux") {
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_rushdino-supervisor-test"))
    } else {
        std::env::current_exe()
            .expect("integration test executable")
            .parent()
            .and_then(Path::parent)
            .expect("Cargo test target directory")
            .join("rushdino-supervisor")
    };
    assert!(
        path.is_file(),
        "build and sign the rushdino-supervisor helper before this test: {}",
        path.display()
    );
    path
}

/// An explicit browser session for the web listener on `port`, from a launch link the
/// way `rushdino open` makes one (ADR 0063).
pub async fn browser_session(state: &rushdino_server::AppState, port: u16) -> String {
    let token = state.browser_sessions.issue_launch_token();
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client")
        .get(format!("http://127.0.0.1:{port}/?launch={token}"))
        .send()
        .await
        .expect("launch");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    response.headers()["location"]
        .to_str()
        .expect("redirect")
        .strip_prefix("/#rushdino-session=")
        .expect("session fragment")
        .to_owned()
}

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
    config.profiles = profiles;
    build_test_app(home, config, CredentialsConfig::default()).await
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
    static SEED: tokio::sync::OnceCell<Vec<u8>> = tokio::sync::OnceCell::const_new();
    let path = home.join("data.db");
    if !path.exists() {
        let seed = SEED
            .get_or_init(|| async {
                let seed_home = tempfile::tempdir().expect("migration seed home");
                let seed_path = seed_home.path().join("data.db");
                let pool = db::init_pool(&seed_path).await.expect("seed pool");
                db::run_migrations(&pool).await.expect("seed migrations");
                let snapshot = seed_home.path().join("snapshot.db");
                sqlx::query("VACUUM INTO ?")
                    .bind(snapshot.to_string_lossy().as_ref())
                    .execute(&pool)
                    .await
                    .expect("complete migration snapshot including WAL");
                pool.close().await;
                tokio::fs::read(snapshot).await.expect("migration snapshot")
            })
            .await;
        tokio::fs::create_dir_all(home)
            .await
            .expect("database home");
        tokio::fs::write(&path, seed)
            .await
            .expect("copy seed database");
    }
    let pool = db::init_pool(&path).await.expect("init pool");
    db::run_migrations(&pool).await.expect("run migrations");
    pool
}

/// Like `build_test_app_with_state`, keeping every setting of `config`.
pub async fn build_configured_test_app(
    home: &Path,
    mut config: AppConfig,
    credentials: CredentialsConfig,
) -> (axum::Router, rushdino_server::AppState) {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");
    rushdino_common::starter_team::ensure_shared_pm(home).expect("shared PM upgrade");
    config.data_dir = home.to_path_buf();
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline smoke agent\n---\n\nYou are the offline smoke-test agent.\n",
    ).expect("seed default workflow agent");
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    config.save_to_path(&config_path).expect("save config");
    credentials
        .save_to_path(&credentials_path)
        .expect("save fixture credentials");
    let pool = Arc::new(test_pool(home).await);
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
        signed::sign_as_operator(app, state.hmac_auth.secret.clone())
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
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("find a free port")
        .port()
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
