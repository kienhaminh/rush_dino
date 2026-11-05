//! Shared harness for CLI E2E tests: disposable runtime homes, the production
//! server on a real listener, the real `rushdino` binary and signed HTTP.

#[path = "../../../server/tests/support/fake_cli.rs"]
pub mod fake_cli;
pub mod process;

#[path = "../../../server/tests/support/responses_mock.rs"]
pub mod responses_mock;

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use axum::Router;
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, Provider, ProviderProfile},
    db, init,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const PROVIDER_KEY: &str = "sk-canary-provider-key-8d2e";
pub const TASK_HEADER: &str = "x-rushdino-task-token";

pub struct Cli {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Cli {
    pub fn envelope(&self) -> Value {
        let lines: Vec<&str> = self.stdout.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(lines.len(), 1, "one JSON line on stdout: {}", self.stdout);
        serde_json::from_str(lines[0]).expect("stdout is one JSON envelope")
    }
}

pub fn run_cli_env(home: &Path, env: &[(&str, &str)], args: &[&str]) -> Cli {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rushdino"));
    command
        .env("RUSHDINO_HOME", home)
        .env_remove("RUSHDINO_TASK_CHANNEL")
        .env_remove("RUSHDINO_TASK_STATE_DIR");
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

/// Whether mode bits stop this process from reading a folder; as root they
/// do not, so checks of an unreadable folder cannot be set up.
pub fn modes_restrict_reads() -> bool {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("probe dir");
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).expect("probe folder");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let restricted = std::fs::read_dir(&locked).is_err();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    restricted
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("addr")
        .port()
}

pub fn write_home(home: &Path, port: u16, secret: &str, llm: Option<&str>) -> AppConfig {
    init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    if let Some(base) = llm {
        config.profiles = vec![ProviderProfile {
            id: "recorded".to_owned(),
            name: "recorded".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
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
        openai_api_key: Some(PROVIDER_KEY.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".to_owned(),
        rushdino_common::config::ProfileSecrets {
            api_key: Some(PROVIDER_KEY.to_owned()),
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
    /// The server's runtime, for what only it issues (caller tokens).
    pub state: rushdino_server::AppState,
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
    let (app, listener, state) = build_server(home, config).await;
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
    Server {
        shutdown,
        join,
        state,
    }
}

async fn build_server(
    home: &Path,
    config: AppConfig,
) -> (Router, tokio::net::TcpListener, rushdino_server::AppState) {
    std::fs::write(
        home.join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nOffline agent.\n",
    )
    .expect("seed agent");
    let credentials = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("load credentials");
    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("open db"),
    );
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
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind server port");
    (app, listener, state)
}

/// A production server on its own runtime; `stop` shuts that runtime down,
/// ending its background tasks the way a process exit would.
pub struct IsolatedServer {
    shutdown: tokio::sync::oneshot::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl IsolatedServer {
    pub async fn stop(self) {
        let _ = self.shutdown.send(());
        let thread = self.thread;
        tokio::task::spawn_blocking(move || thread.join())
            .await
            .expect("join")
            .expect("server thread");
    }
}

pub async fn start_isolated_server(home: &Path, config: AppConfig) -> IsolatedServer {
    let home = home.to_path_buf();
    let (ready, started) = tokio::sync::oneshot::channel::<()>();
    let (shutdown, stopped) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("server runtime");
        runtime.block_on(async move {
            let (app, listener, _state) = build_server(&home, config).await;
            let _ = ready.send(());
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .expect("serve");
        });
        runtime.shutdown_timeout(Duration::from_secs(2));
    });
    started.await.expect("server started");
    IsolatedServer { shutdown, thread }
}

pub async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

pub struct Http {
    base: String,
    secret: Option<String>,
    task_token: Option<String>,
    client: reqwest::Client,
}

impl Http {
    pub fn new(port: u16, secret: Option<&str>) -> Self {
        Self {
            base: format!("http://127.0.0.1:{port}"),
            secret: secret.map(str::to_owned),
            task_token: None,
            client: reqwest::Client::new(),
        }
    }

    /// Presents a task credential instead of the operator signature.
    pub fn task(port: u16, token: &str) -> Self {
        Self {
            task_token: Some(token.to_owned()),
            ..Self::new(port, None)
        }
    }

    pub async fn send(
        &self,
        method: &str,
        path_and_query: &str,
        body: Option<Vec<u8>>,
    ) -> (u16, Value) {
        let path = path_and_query.split('?').next().unwrap();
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
        if let Some(token) = &self.task_token {
            request = request.header(TASK_HEADER, token);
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

    pub async fn invoke(&self, command: &str, version: u32, arguments: Value) -> (u16, Value) {
        self.post(
            "/api/commands/v1/invoke",
            &json!({
                "protocolVersion": 1,
                "commandId": command,
                "contractVersion": version,
                "requestId": uuid::Uuid::new_v4().to_string(),
                "arguments": arguments,
            }),
        )
        .await
    }
}

/// A restart revokes every task credential; the operator renews a live
/// task's binding through its admission receipt, found by request ID.
pub async fn renew(operator: &Http, home: &Path, task_id: &str) -> String {
    let db = sqlx::SqlitePool::connect(&format!("sqlite://{}", home.join("data.db").display()))
        .await
        .expect("open db");
    let request: String =
        sqlx::query_scalar("SELECT request_id FROM command_task_admissions WHERE task_id = ?")
            .bind(task_id)
            .fetch_one(&db)
            .await
            .expect("admission request");
    db.close().await;
    let (status, receipt) = operator
        .get(&format!("/api/commands/v1/receipts/{request}"))
        .await;
    assert_eq!(status, 202, "{receipt}");
    receipt["data"]["credential"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("no renewed credential: {receipt}"))
        .to_owned()
}

pub fn stable(envelope: &Value, volatile: &[&str]) -> Value {
    let mut envelope = envelope.clone();
    for key in volatile {
        envelope.as_object_mut().expect("envelope").remove(*key);
    }
    envelope
}

pub fn ids(items: &Value) -> Vec<String> {
    items
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].as_str().expect("id").to_owned())
        .collect()
}

pub fn assert_error(envelope: &Value, code: &str) {
    assert_eq!(envelope["status"], "failed", "{envelope}");
    assert_eq!(envelope["error"]["code"], code, "{envelope}");
    assert!(envelope["error"]["recovery"].is_string(), "{envelope}");
    assert_eq!(envelope["protocolVersion"], 1, "{envelope}");
}

#[derive(Default)]
pub struct Evidence {
    pub events: Vec<Value>,
}

impl Evidence {
    pub fn record(&mut self, case: &str, adapter: &str, detail: Value) {
        self.events
            .push(json!({"seq": self.events.len() + 1, "case": case, "adapter": adapter, "detail": detail}));
    }

    pub fn cli(&mut self, case: &str, args: &[&str], out: &Cli) {
        self.record(
            case,
            "cli",
            json!({"args": args, "exit": out.code, "stdout": out.stdout, "stderr": out.stderr}),
        );
    }

    pub fn transcript(&self) -> String {
        serde_json::to_string(&self.events).unwrap()
    }
}

pub fn head_commit() -> String {
    Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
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
