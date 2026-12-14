//! Shared harness for CLI E2E tests: disposable runtime homes, the production
//! server on a real listener, the real `rushdino` binary and signed HTTP.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use axum::Router;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    init, test_db, AppConfig, CredentialsConfig,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const PROVIDER_KEY: &str = "sk-canary-provider-key-8d2e";

pub struct Cli {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Cli {
    pub fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim())
            .unwrap_or_else(|_| panic!("expected JSON stdout, got: {}", self.stdout))
    }
}

fn run_cli_env(home: &Path, env: &[(&str, &str)], args: &[&str]) -> Cli {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rushdino"));
    command.env("RUSHDINO_HOME", home);
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.args(args).output().expect("run rushdino");
    Cli {
        code: output.status.code().expect("exit code"),
        stdout: String::from_utf8(output.stdout).expect("utf8 stdout"),
        stderr: String::from_utf8(output.stderr).expect("utf8 stderr"),
    }
}

pub async fn cli_env(home: &Path, env: &[(&str, &str)], args: &[&str]) -> Cli {
    let home = home.to_path_buf();
    let env: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run_cli_env(&home, &env, &args)
    })
    .await
    .expect("cli task")
}

pub async fn cli(home: &Path, args: &[&str]) -> Cli {
    cli_env(home, &[], args).await
}

/// A port nothing listens on yet. Tests run in parallel and the OS can hand a just-released
/// port out again, so a port is never returned twice in one test process.
pub fn free_port() -> u16 {
    static HANDED_OUT: std::sync::Mutex<std::collections::BTreeSet<u16>> =
        std::sync::Mutex::new(std::collections::BTreeSet::new());
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("free port")
            .local_addr()
            .expect("addr")
            .port();
        if HANDED_OUT.lock().expect("ports").insert(port) {
            return port;
        }
    }
}

pub fn write_home(home: &Path, port: u16, secret: &str, llm: Option<&str>) -> AppConfig {
    init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    // Never pick up codex or claude signed in on this machine: tests must not reach a real model.
    config.local_clis.discover_system_paths = false;
    config.db_path = home.join("data.db");
    if let Some(base) = llm {
        config.profiles = vec![ProviderProfile {
            id: "recorded".to_owned(),
            name: "recorded".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: Some(format!(
                "{}/v1",
                base.trim_end_matches('/').trim_end_matches("/v1")
            )),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "recorded".to_owned(),
            model: "gpt-6.1-terra".to_owned(),
        });
    }
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".to_owned(),
        rushdino_common::config::ProfileSecrets {
            access_token: Some(PROVIDER_KEY.to_owned()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    config
}

/// A production server on a real listener; `stop` shuts it down so another
/// can start on the same home and database.
pub struct Server {
    shutdown: tokio::sync::oneshot::Sender<()>,
    join: tokio::task::JoinHandle<()>,
}

impl Server {
    pub async fn stop(self) {
        let _ = self.shutdown.send(());
        let abort = self.join.abort_handle();
        if tokio::time::timeout(Duration::from_secs(10), self.join)
            .await
            .is_err()
        {
            abort.abort();
        }
    }
}

pub async fn start_server(home: &Path, config: AppConfig) -> Server {
    let (app, listener, _state) = build_server(home, config).await;
    let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(async {
            if stopped.await.is_err() {
                std::future::pending::<()>().await;
            }
        })
        .await
        .expect("serve")
    });
    Server { shutdown, join }
}

async fn build_server(
    home: &Path,
    config: AppConfig,
) -> (Router, tokio::net::TcpListener, rushdino_server::AppState) {
    let credentials = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("load credentials");
    let pool = Arc::new(test_db::file_pool(&config.db_path).await.expect("open db"));
    let seed = rushdino_agent::AgentManager::with_pool(pool.clone(), home.join("agents"));
    seed.save_bot(&rushdino_agent::AgentTemplate {
        id: "software-engineer".to_owned(),
        slug: "software-engineer".to_owned(),
        is_main: false,
        display_name: None,
        description: "Offline agent".to_owned(),
        system_prompt: "Offline agent.".to_owned(),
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
    .expect("seed agent");
    let port = config.port;
    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build server");
    state
        .start_background_workers()
        .await
        .expect("start background workers");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind server port");
    (app, listener, state)
}

pub struct Http {
    base: String,
    secret: Option<String>,
    client: reqwest::Client,
}

impl Http {
    pub fn new(port: u16, secret: Option<&str>) -> Self {
        Self {
            base: format!("http://127.0.0.1:{port}"),
            secret: secret.map(str::to_owned),
            client: reqwest::Client::new(),
        }
    }

    pub async fn send(
        &self,
        method: &str,
        path_and_query: &str,
        body: Option<Vec<u8>>,
    ) -> (u16, Value) {
        // Signatures cover the query string too (API version 3).
        let path = path_and_query;
        let bytes = body.clone().unwrap_or_default();
        let mut request = self.client.request(
            method.parse().expect("method"),
            format!("{}{path_and_query}", self.base),
        );
        if let Some(secret) = &self.secret {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let nonce = uuid::Uuid::new_v4().simple().to_string();
            let signature = compute_hmac(
                secret.as_bytes(),
                &canonical_message(now, &nonce, method, path, &bytes),
            );
            request = request.header(
                "authorization",
                format!("HMAC-SHA256 {now}.{nonce}.{signature}"),
            );
        }
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body);
        }
        let response = request.send().await.expect("http send");
        let status = response.status().as_u16();
        let text = response.text().await.expect("body");
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.send("GET", path, None).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        self.send("POST", path, Some(body.to_string().into_bytes()))
            .await
    }
}

/// Writes manifest, events, replay instruction, extra files and SHA-256 sums
/// to `$CARGO_TARGET_TMPDIR/<name>/`, outside the disposable homes.
pub fn write_evidence(
    name: &str,
    manifest: &Value,
    events: &[Value],
    replay: &str,
    extra: &[(&str, String)],
) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("evidence dir");
    let events: String = events.iter().map(|event| format!("{event}\n")).collect();
    let mut files = vec![
        (
            "manifest.json",
            serde_json::to_string_pretty(manifest).unwrap() + "\n",
        ),
        ("events.jsonl", events),
        ("REPLAY.txt", replay.to_owned()),
    ];
    files.extend(extra.iter().cloned());
    let mut sums = String::new();
    for (file, content) in &files {
        std::fs::write(dir.join(file), content).expect("write evidence");
        sums.push_str(&format!(
            "{:x}  {file}\n",
            Sha256::digest(content.as_bytes())
        ));
    }
    std::fs::write(dir.join("SHA256SUMS"), sums).expect("write sums");
    dir
}
