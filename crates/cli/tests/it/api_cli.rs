//! `rushdino api` drives any server route with a signed request, refuses a dangerous write
//! without `--yes` before sending it, and `rushdino api routes` lists the same catalog the server
//! serves. Writes the transcript to `$CARGO_TARGET_TMPDIR/api_cli.json`.
//!
//! Failure modes this guards:
//! - the CLI sends unsigned requests, so an HMAC server answers 401;
//! - a dangerous write without `--yes` reaches the server and changes state;
//! - `--yes` does not let the write through;
//! - a 4xx exits zero or prints the error body on stdout;
//! - `--data-stdin` drops the body;
//! - the CLI's route list differs from the server's, or misses a route, a purpose or a danger mark.
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};

const SECRET: &str = "api-cli-secret";

struct Call {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Call {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).expect("JSON stdout")
    }

    fn record(&self, args: &[&str]) -> Value {
        json!({ "args": args, "exit": self.code, "stdout": self.stdout, "stderr": self.stderr })
    }
}

async fn rushdino(home: &Path, args: &[&str], stdin: Option<&str>) -> Call {
    let home = home.to_path_buf();
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let stdin = stdin.map(str::to_owned);
    tokio::task::spawn_blocking(move || run(&home, &args, stdin))
        .await
        .expect("run rushdino")
}

fn run(home: &Path, args: &[String], stdin: Option<String>) -> Call {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .env("RUSHDINO_HOME", home)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rushdino");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.unwrap_or_default().as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait rushdino");
    Call {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[tokio::test]
async fn api_command_drives_routes_and_refuses_dangerous_writes() {
    let home = tempfile::tempdir().expect("temp home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.security.hmac_auth_enabled = true;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("open db"),
    );
    let (app, _state) = rushdino_server::build_app_with_state(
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
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let base = format!("http://127.0.0.1:{port}");
    let unsigned = reqwest::get(format!("{base}/api/config"))
        .await
        .expect("unsigned request")
        .status();
    assert_eq!(unsigned, 401, "the server must require a signature");

    let mut transcript = Vec::new();
    let mut log = |args: &'static [&'static str], call: &Call| {
        transcript.push(call.record(args));
    };

    const CONFIG: &[&str] = &["api", "GET", "/api/config", "--json"];
    let config_call = rushdino(home, CONFIG, None).await;
    log(CONFIG, &config_call);
    assert_eq!(config_call.code, 0, "{}", config_call.stderr);
    let config = config_call.json();
    assert_eq!(config["status"], 200, "{config}");
    assert_eq!(config["body"]["port"], port, "{config}");

    const ENGAGE: &[&str] = &["api", "POST", "/api/system/kill-switch", "--data-stdin"];
    let engage = rushdino(home, ENGAGE, Some(r#"{"engaged":true}"#)).await;
    log(ENGAGE, &engage);
    assert_eq!(engage.code, 0, "{}", engage.stderr);
    let engaged: Value = serde_json::from_str(&engage.stdout).expect("raw JSON body");
    assert_eq!(engaged["engaged"], true, "{engaged}");

    const RELEASE: &[&str] = &[
        "api",
        "POST",
        "/api/system/kill-switch",
        "--data",
        r#"{"engaged":false}"#,
    ];
    let refused = rushdino(home, RELEASE, None).await;
    log(RELEASE, &refused);
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    assert!(refused.stdout.is_empty(), "{}", refused.stdout);
    assert!(refused.stderr.contains("--yes"), "{}", refused.stderr);
    assert!(
        refused.stderr.contains("releases the kill switch"),
        "{}",
        refused.stderr
    );

    const STATE: &[&str] = &["api", "GET", "/api/system/kill-switch"];
    let still = rushdino(home, STATE, None).await;
    log(STATE, &still);
    assert_eq!(
        still.json()["engaged"],
        true,
        "refused write reached the server"
    );

    const RELEASE_YES: &[&str] = &[
        "api",
        "POST",
        "/api/system/kill-switch",
        "--data",
        r#"{"engaged":false}"#,
        "--yes",
    ];
    let released = rushdino(home, RELEASE_YES, None).await;
    log(RELEASE_YES, &released);
    assert_eq!(released.code, 0, "{}", released.stderr);
    let after = rushdino(home, STATE, None).await;
    log(STATE, &after);
    assert_eq!(after.json()["engaged"], false, "{}", after.stdout);

    const MISSING: &[&str] = &["api", "GET", "/api/workflows/does-not-exist", "--json"];
    let missing = rushdino(home, MISSING, None).await;
    log(MISSING, &missing);
    assert_eq!(missing.code, 1, "{}", missing.stdout);
    assert!(missing.stdout.is_empty(), "{}", missing.stdout);
    let error: Value = serde_json::from_str(&missing.stderr).expect("JSON error on stderr");
    assert!(
        error["status"]
            .as_u64()
            .is_some_and(|s| (400..500).contains(&s)),
        "{error}"
    );

    const ROUTES: &[&str] = &["api", "routes", "--json"];
    let routes_call = rushdino(home, ROUTES, None).await;
    log(ROUTES, &routes_call);
    assert_eq!(routes_call.code, 0, "{}", routes_call.stderr);
    let routes = routes_call.json();
    let routes = routes.as_array().expect("route array");
    let find = |method: &str, path: &str| {
        routes
            .iter()
            .find(|r| r["method"] == method && r["path"] == path)
            .unwrap_or_else(|| panic!("{method} {path} missing"))
    };
    assert_eq!(find("GET", "/api/config")["danger"], Value::Null);
    find("GET", "/api/routes");
    assert_eq!(
        find("PATCH", "/api/credentials")["danger"],
        "changes credentials"
    );
    assert_eq!(
        find("DELETE", "/api/projects/:id")["danger"],
        "deletes data"
    );
    assert!(
        routes
            .iter()
            .all(|r| r["purpose"].as_str().is_some_and(|p| !p.is_empty())),
        "every route needs a purpose"
    );

    const SERVED: &[&str] = &["api", "GET", "/api/routes"];
    let served = rushdino(home, SERVED, None).await;
    assert_eq!(served.code, 0, "{}", served.stderr);
    assert_eq!(
        served.json(),
        Value::Array(routes.clone()),
        "CLI and server catalogs differ"
    );

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("api_cli.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "calls": transcript,
            "routeCount": routes.len(),
            "dangerousRoutes": routes.iter().filter(|r| !r["danger"].is_null()).collect::<Vec<_>>(),
        }))
        .unwrap(),
    )
    .expect("write artifact");
}
