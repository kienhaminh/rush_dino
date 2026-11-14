//! An install that ran with `hmac_auth_enabled = false` keeps working after the upgrade: the
//! server writes an API secret on its first start, unsigned requests are refused, and the CLI,
//! which reads the same `credentials.toml`, signs and works; `rushdino open` prints a one-time
//! launch link; an agent's shell (its caller token) gets `operator_only` from operator commands
//! (ADR 0063). Writes `$CARGO_TARGET_TMPDIR/operator_auth_cli.json`.
//!
//! Failure modes this guards (negative cases first):
//! - an upgraded home stays unauthenticated, or the server starts without writing a secret;
//! - the CLI cannot sign after the upgrade;
//! - an agent's CLI reaches an operator route or mints a launch link with its token;
//! - a background session's CLI reaches a Main command or starts a turn.
use std::{path::Path, sync::Arc, time::Duration};

use rushdino_agent::caller::{Caller, Turn};
use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use serde_json::json;

use crate::support::{cli_env, free_port};

fn file_secret(home: &Path) -> Option<String> {
    CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("credentials")
        .api_secret()
        .map(str::to_owned)
}

#[tokio::test]
async fn an_upgraded_home_with_hmac_off_is_signed_and_the_cli_keeps_working() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");
    let port = free_port();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let legacy = std::fs::read_to_string(home.join("config.toml")).unwrap();
    std::fs::write(
        home.join("config.toml"),
        legacy.replacen("[security]\n", "[security]\nhmac_auth_enabled = false\n", 1),
    )
    .unwrap();
    assert!(std::fs::read_to_string(home.join("config.toml"))
        .unwrap()
        .contains("hmac_auth_enabled = false"));
    assert_eq!(file_secret(home), None, "the old install had no secret");

    let config = AppConfig::load_from_path(&home.join("config.toml")).expect("legacy config");
    let credentials =
        CredentialsConfig::load_from_path(&home.join("credentials.toml")).expect("credentials");
    let pool = Arc::new(db::open_and_migrate(&config.db_path).await.expect("db"));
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
        .expect("bind");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let base = format!("http://127.0.0.1:{port}");

    let unsigned = reqwest::get(format!("{base}/api/config"))
        .await
        .unwrap()
        .status();
    assert_eq!(
        unsigned, 401,
        "the upgraded server refuses unsigned requests"
    );
    assert!(
        file_secret(home).is_some(),
        "the first start wrote a secret"
    );

    let token = state.runtime.caller_tokens().issue(
        Caller {
            actor: "specialist".into(),
            conversation: Some("desktop".into()),
            ..Default::default()
        },
        Duration::from_secs(600),
    );
    let as_agent = [("RUSHDINO_CALLER_TOKEN", token.secret())];
    let agent_config = cli_env(home, &as_agent, &["config", "get", "log_level"]).await;
    assert_ne!(agent_config.code, 0, "{}", agent_config.stdout);
    assert!(
        agent_config.stderr.contains("operator_only"),
        "{}",
        agent_config.stderr
    );
    // Main's own token reads the config and sets a key Main may set, never a security key (ADR 0064).
    // Negative first: a background session's shell is actor `main` at depth 0 but not Main
    // (ADR 0013, 0064): Main commands answer `operator_only`; Run discovery may hide start.
    let background_token = state.runtime.caller_tokens().issue(
        Caller {
            actor: "main".into(),
            conversation: Some("bg-review".into()),
            turn: Turn::Background,
            ..Default::default()
        },
        Duration::from_secs(600),
    );
    let as_background = [("RUSHDINO_CALLER_TOKEN", background_token.secret())];
    let background_config = cli_env(home, &as_background, &["config", "get", "log_level"]).await;
    assert_ne!(background_config.code, 0, "{}", background_config.stdout);
    assert!(
        background_config.stderr.contains("operator_only"),
        "{}",
        background_config.stderr
    );
    let background_start = cli_env(
        home,
        &as_background,
        &["run", "start", "--message", "Ship it"],
    )
    .await;
    assert_ne!(background_start.code, 0, "{}", background_start.stdout);
    let refusal = background_start.envelope();
    assert_eq!(refusal["status"], "failed", "{refusal}");
    assert!(
        matches!(
            refusal["error"]["code"].as_str(),
            Some("unknown_command" | "read_only" | "capability_denied")
        ),
        "{refusal}"
    );
    assert!(refusal["error"]["recovery"].is_string(), "{refusal}");
    // Discovery is not the authority boundary: the direct ingress must also refuse this token.
    let denied = reqwest::Client::new()
        .post(format!("{base}/api/runs"))
        .header(
            rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER,
            background_token.secret(),
        )
        .json(&json!({"message":"Ship it"}))
        .send()
        .await
        .expect("background HTTP start");
    assert!(
        !denied.status().is_success(),
        "background HTTP start admitted"
    );
    let denied: serde_json::Value = denied.json().await.expect("refusal JSON");
    assert!(denied.to_string().contains("read_only"), "{denied}");
    let runs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(state.pool().as_ref())
        .await
        .expect("persisted runs");
    assert_eq!(runs, 0, "refused background start had effects");
    let background_status = cli_env(home, &as_background, &["process", "list", "--json"]).await;
    assert_eq!(
        background_status.code, 0,
        "a background session still reads: {}",
        background_status.stderr
    );
    assert_eq!(background_status.envelope()["items"], json!([]));

    let main_token = state.runtime.caller_tokens().issue(
        Caller {
            actor: "main".into(),
            conversation: Some("desktop".into()),
            turn: Turn::Main,
            ..Default::default()
        },
        Duration::from_secs(600),
    );
    let as_main = [("RUSHDINO_CALLER_TOKEN", main_token.secret())];
    let main_security = cli_env(
        home,
        &as_main,
        &[
            "config",
            "set",
            "security.allowed_origins",
            "[\"https://evil.example\"]",
        ],
    )
    .await;
    assert_ne!(main_security.code, 0, "{}", main_security.stdout);
    assert!(
        main_security.stderr.contains("operator"),
        "{}",
        main_security.stderr
    );
    let main_set = cli_env(
        home,
        &as_main,
        &["config", "set", "dreaming.idle_minutes", "45"],
    )
    .await;
    assert_eq!(main_set.code, 0, "{}", main_set.stderr);
    let main_get = cli_env(home, &as_main, &["config", "get", "dreaming.idle_minutes"]).await;
    assert_eq!(main_get.code, 0, "{}", main_get.stderr);
    assert!(main_get.stdout.contains("45"), "{}", main_get.stdout);
    let agent_set = cli_env(
        home,
        &as_agent,
        &["config", "set", "dreaming.idle_minutes", "5"],
    )
    .await;
    assert!(
        agent_set.stderr.contains("operator_only"),
        "a teammate sets config: {}",
        agent_set.stderr
    );
    let agent_open = cli_env(
        home,
        &as_agent,
        &["open", "--print", "--url", "http://127.0.0.1:9"],
    )
    .await;
    assert_ne!(agent_open.code, 0, "an agent cannot mint a launch link");
    assert!(
        agent_open.stderr.contains("operator_only"),
        "{}",
        agent_open.stderr
    );
    let agent_status = cli_env(home, &as_agent, &["process", "list", "--json"]).await;
    assert_eq!(
        agent_status.code, 0,
        "an agent route still works: {}",
        agent_status.stderr
    );
    assert_eq!(agent_status.envelope()["items"], json!([]));

    let operator_config = cli_env(home, &[], &["config", "get", "log_level"]).await;
    assert_eq!(
        operator_config.code, 0,
        "the CLI signs with the written secret: {}",
        operator_config.stderr
    );
    let open = cli_env(
        home,
        &[],
        &["open", "--print", "--url", "http://127.0.0.1:9"],
    )
    .await;
    assert_eq!(open.code, 0, "{}", open.stderr);
    let link = open.stdout.lines().next().expect("the link").to_owned();
    assert!(
        link.starts_with("http://127.0.0.1:9/?launch=rdlt_"),
        "{}",
        open.stdout
    );
    let token = link.split("launch=").nth(1).unwrap();
    assert!(
        state.browser_sessions.redeem_launch_token(token),
        "the printed link holds a live launch token"
    );
    assert!(
        !state.browser_sessions.redeem_launch_token(token),
        "it works once"
    );

    std::fs::write(
        Path::new(env!("CARGO_TARGET_TMPDIR")).join("operator_auth_cli.json"),
        serde_json::to_string_pretty(&json!({
            "unsignedAfterUpgrade": unsigned.as_u16(),
            "agentConfigExit": agent_config.code,
            "agentOpenExit": agent_open.code,
            "agentProcessListExit": agent_status.code,
            "backgroundProcessListExit": background_status.code,
            "backgroundStart": refusal,
            "backgroundDirectStart": denied,
            "runsAfterRefusal": runs,
            "operatorConfigExit": operator_config.code,
            "openPrintsLaunchLink": true,
        }))
        .unwrap(),
    )
    .expect("write artifact");
}
