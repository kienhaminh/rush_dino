//! Integration tests for unified REST error envelopes, CLI bug fixes, and REST CLI domains.
use reqwest::StatusCode;
use rushdino_common::{error::ApiErrorEnvelope, init};
use serde_json::json;

use crate::support::{cli, free_port, start_server, write_home, Http};

const SECRET: &str = "rest-cli-test-secret";

#[tokio::test]
async fn doctor_health_and_status_return_nonzero_when_server_unreachable() {
    let home = tempfile::tempdir().expect("home");
    let port = free_port();
    write_home(home.path(), port, SECRET, None);

    for args in [
        vec!["doctor"],
        vec!["doctor", "--json"],
        vec!["health"],
        vec!["status"],
    ] {
        let out = cli(home.path(), &args).await;
        assert_ne!(
            out.code, 0,
            "{args:?} must fail with non-zero exit when server is unreachable; stdout={} stderr={}",
            out.stdout, out.stderr
        );
        assert!(
            !out.stdout.contains("No issues detected") && !out.stdout.contains("No issues found"),
            "{args:?} must not report healthy when server is unreachable: {}",
            out.stdout
        );
    }
}

#[tokio::test]
async fn reset_refuses_non_interactively_without_yes_and_deletes_with_yes() {
    let home = tempfile::tempdir().expect("home");
    init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let sentinel = home.path().join("keep-me.txt");
    std::fs::write(&sentinel, "precious").expect("write sentinel");

    let refused = cli(home.path(), &["reset"]).await;
    assert_ne!(
        refused.code, 0,
        "reset without --yes must refuse non-interactively: stdout={} stderr={}",
        refused.stdout, refused.stderr
    );
    assert!(
        sentinel.exists(),
        "reset without --yes must not delete home"
    );

    let confirmed = cli(home.path(), &["reset", "--yes"]).await;
    assert_eq!(
        confirmed.code, 0,
        "reset --yes must succeed: stdout={} stderr={}",
        confirmed.stdout, confirmed.stderr
    );
    assert!(!home.path().exists(), "reset --yes must remove home dir");
}

#[tokio::test]
async fn init_remote_configures_the_https_listener_and_public_address() {
    let home = tempfile::tempdir().expect("home");
    let out = cli(
        home.path(),
        &[
            "init",
            "--remote",
            "--url",
            "https://rushdino.example.com:28843/",
        ],
    )
    .await;
    assert_eq!(
        out.code, 0,
        "init --remote must succeed: stdout={} stderr={}",
        out.stdout, out.stderr
    );
    assert!(
        out.stdout.contains("rushdino connect-code"),
        "{}",
        out.stdout
    );
    let config = rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml"))
        .expect("config");
    assert_eq!(config.remote.mode, rushdino_common::config::RemoteMode::Tls);
    assert_eq!(
        config.remote.public_url.as_deref(),
        Some("https://rushdino.example.com:28843")
    );

    let plain = cli(
        home.path(),
        &["init", "--remote", "--url", "http://x.example"],
    )
    .await;
    assert_ne!(plain.code, 0, "an http:// address is refused");
}

#[tokio::test]
async fn middleware_and_auth_errors_return_structured_api_error_envelope() {
    let home = tempfile::tempdir().expect("home");
    let port = free_port();
    let config = write_home(home.path(), port, SECRET, None);
    let server = start_server(home.path(), config).await;
    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");

    // 401 missing Authorization header -> ApiErrorEnvelope
    let unauth = client
        .get(format!("{base}/api/config"))
        .send()
        .await
        .expect("unauth request");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    let unauth_env: ApiErrorEnvelope = unauth.json().await.expect("401 ApiErrorEnvelope JSON");
    assert_eq!(unauth_env.code.as_deref(), Some("unauthenticated"));
    assert!(!unauth_env.retryable);

    // A proxy on loopback cannot start a local pairing on behalf of another computer.
    let proxied = client
        .post(format!("{base}/api/pair/start"))
        .header("x-forwarded-for", "198.51.100.7")
        .json(&json!({}))
        .send()
        .await
        .expect("proxied pairing request");
    assert_eq!(proxied.status(), StatusCode::FORBIDDEN);
    let refused: ApiErrorEnvelope = proxied.json().await.expect("403 ApiErrorEnvelope JSON");
    assert_eq!(refused.code.as_deref(), Some("pairing_needs_code"));
    assert!(!refused.retryable);

    // 413 oversized authenticated body -> ApiErrorEnvelope (not CommandResult)
    let huge = vec![b'a'; 2 * 1024 * 1024 + 64];
    let http = Http::new(port, Some(SECRET));
    let (status_413, body_413) = http.send("POST", "/api/runs", Some(huge)).await;
    assert_eq!(status_413, 413, "{body_413}");
    let env_413: ApiErrorEnvelope =
        serde_json::from_value(body_413.clone()).expect("413 ApiErrorEnvelope JSON");
    assert_eq!(env_413.code.as_deref(), Some("payload_too_large"));
    assert!(!env_413.retryable);

    // 429 rate limited -> ApiErrorEnvelope
    let mut env_429: Option<ApiErrorEnvelope> = None;
    for _ in 0..40 {
        let resp = client
            .post(format!("{base}/api/chat"))
            .header("authorization", "HMAC invalid")
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .expect("rate limit probe");
        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            env_429 = Some(resp.json().await.expect("429 ApiErrorEnvelope JSON"));
            break;
        }
    }
    let env_429 = env_429.expect("expected 429 rate limit response");
    assert_eq!(env_429.code.as_deref(), Some("rate_limited"));
    assert!(env_429.retryable);

    server.stop().await;
}

#[tokio::test]
async fn agents_get_and_patch_endpoints_and_cli_update_work() {
    let home = tempfile::tempdir().expect("home");
    let port = free_port();
    let config = write_home(home.path(), port, SECRET, None);
    let server = start_server(home.path(), config).await;
    let http = Http::new(port, Some(SECRET));

    // Seeded bot exists via GET /api/agents/:id
    let (status, bot) = http.get("/api/agents/software-engineer").await;
    assert_eq!(status, 200, "{bot}");
    assert_eq!(bot["slug"], "software-engineer");
    let bot_id = bot["id"].as_str().unwrap();
    assert_eq!(uuid::Uuid::parse_str(bot_id).unwrap().get_version_num(), 4);

    // Missing bot returns 404 on GET and PATCH (never creates)
    let (status, _) = http.get("/api/agents/nonexistent-bot").await;
    assert_eq!(status, 404);
    let (status, _) = http
        .send(
            "PATCH",
            "/api/agents/nonexistent-bot",
            Some(
                json!({"displayName": "Should Not Exist"})
                    .to_string()
                    .into_bytes(),
            ),
        )
        .await;
    assert_eq!(status, 404);

    // CLI `agent update` renames displayName while preserving description
    let updated = cli(
        home.path(),
        &[
            "agent",
            "update",
            "software-engineer",
            "--display-name",
            "Linh - Engineer",
            "--json",
        ],
    )
    .await;
    assert_eq!(updated.code, 0, "{}", updated.stderr);
    let updated_json = updated.json();
    assert_eq!(updated_json["id"], bot_id);
    assert_eq!(updated_json["name"], "Linh - Engineer");
    assert_eq!(updated_json["description"], "Offline agent");

    // CLI `agent update` fails cleanly on unknown bot
    let missing = cli(
        home.path(),
        &[
            "agent",
            "update",
            "nonexistent-bot",
            "--display-name",
            "Ghost",
        ],
    )
    .await;
    assert_ne!(missing.code, 0);
    assert!(missing.stderr.contains("404"), "{}", missing.stderr);

    // CLI `agent get` shows displayName prominently
    let got = cli(home.path(), &["agent", "get", "software-engineer"]).await;
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert!(got.stdout.contains("Linh - Engineer"), "{}", got.stdout);

    server.stop().await;
}

#[tokio::test]
async fn unified_run_cli_supports_start_idempotency_get_wait_list_and_abort() {
    let home = tempfile::tempdir().expect("home");
    let port = free_port();
    let config = write_home(home.path(), port, SECRET, Some("http://127.0.0.1:9"));
    let server = start_server(home.path(), config).await;

    // `run start` with `--request-id` replays the same run ID
    let start1 = cli(
        home.path(),
        &[
            "run",
            "start",
            "--message",
            "Idempotent CLI run",
            "--request-id",
            "cli-req-123",
            "--json",
        ],
    )
    .await;
    assert_eq!(start1.code, 0, "{}", start1.stderr);
    let run1 = start1.json();
    let run_id = run1["id"].as_str().expect("run id").to_owned();

    let start2 = cli(
        home.path(),
        &[
            "run",
            "start",
            "--message",
            "Idempotent CLI run",
            "--request-id",
            "cli-req-123",
            "--json",
        ],
    )
    .await;
    assert_eq!(start2.code, 0, "{}", start2.stderr);
    assert_eq!(start2.json()["id"], run_id);

    // Different payload with same `--request-id` is refused locally by journal
    let conflict = cli(
        home.path(),
        &[
            "run",
            "start",
            "--message",
            "Different message",
            "--request-id",
            "cli-req-123",
            "--json",
        ],
    )
    .await;
    assert_ne!(conflict.code, 0);

    let got = cli(home.path(), &["run", "get", &run_id, "--json"]).await;
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(got.json()["snapshot"]["id"], run_id);

    let listed = cli(home.path(), &["run", "list", "--json"]).await;
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    assert!(listed.json()["items"]
        .as_array()
        .is_some_and(|items| items.iter().any(|r| r["id"] == run_id)));

    let waited = cli(
        home.path(),
        &["run", "wait", &run_id, "--timeout-ms", "100", "--json"],
    )
    .await;
    assert_eq!(waited.code, 0, "{}", waited.stderr);
    assert_eq!(waited.json()["id"], run_id);

    // Direct HTTP > 60_000ms timeout cap must return 400
    let http = Http::new(port, Some(SECRET));
    let (status_bad, bad_wait) = http
        .get(&format!("/api/runs/{run_id}/wait?timeoutMs=60001"))
        .await;
    assert_eq!(status_bad, 400, "{bad_wait}");

    let aborted = cli(home.path(), &["run", "abort", &run_id, "--json"]).await;
    assert_eq!(aborted.code, 0, "{}", aborted.stderr);

    server.stop().await;
}

#[tokio::test]
async fn routine_channel_profile_space_and_session_reset_cli_work() {
    let home = tempfile::tempdir().expect("home");
    let port = free_port();
    // `routine run` admits a turn, which needs a chat model; port 9 refuses, so no model runs.
    let config = write_home(home.path(), port, SECRET, Some("http://127.0.0.1:9"));
    let server = start_server(home.path(), config).await;

    // `routine` CRUD + run + runs
    let created = cli(
        home.path(),
        &[
            "routine",
            "create",
            "--agent",
            "software-engineer",
            "--name",
            "Daily Check",
            "--prompt",
            "Inspect status",
            "--interval-secs",
            "3600",
            "--json",
        ],
    )
    .await;
    assert_eq!(created.code, 0, "{}", created.stderr);
    let loop_item = created.json();
    let loop_id = loop_item["id"].as_str().expect("loop id").to_owned();

    let got = cli(home.path(), &["routine", "get", &loop_id, "--json"]).await;
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(got.json()["name"], "Daily Check");

    let updated = cli(
        home.path(),
        &[
            "routine",
            "update",
            &loop_id,
            "--name",
            "Hourly Check",
            "--enabled",
            "false",
            "--json",
        ],
    )
    .await;
    assert_eq!(updated.code, 0, "{}", updated.stderr);
    assert_eq!(updated.json()["name"], "Hourly Check");
    assert_eq!(updated.json()["enabled"], false);

    let triggered = cli(home.path(), &["routine", "run", &loop_id, "--json"]).await;
    assert_eq!(triggered.code, 0, "{}", triggered.stderr);

    let runs = cli(home.path(), &["routine", "runs", &loop_id, "--json"]).await;
    assert_eq!(runs.code, 0, "{}", runs.stderr);
    assert!(runs.json()["items"].is_array());

    let deleted = cli(home.path(), &["routine", "delete", &loop_id, "--json"]).await;
    assert_eq!(deleted.code, 0, "{}", deleted.stderr);
    assert_eq!(deleted.json()["deleted"], true);

    // `channel list`, `profile list`, `space list`
    let channels = cli(home.path(), &["channel", "list", "--json"]).await;
    assert_eq!(channels.code, 0, "{}", channels.stderr);
    assert!(channels.json().is_array());

    let profiles = cli(home.path(), &["profile", "list", "--json"]).await;
    assert_eq!(profiles.code, 0, "{}", profiles.stderr);
    assert!(profiles.json().is_array());

    let spaces = cli(home.path(), &["space", "list", "--json"]).await;
    assert_eq!(spaces.code, 0, "{}", spaces.stderr);
    assert!(spaces.json()["items"].is_array(), "{}", spaces.stdout);

    // `session reset desktop`
    let reset = cli(home.path(), &["session", "reset", "desktop", "--json"]).await;
    assert_eq!(reset.code, 0, "{}", reset.stderr);
    assert_eq!(reset.json()["id"], "desktop");

    server.stop().await;
}
