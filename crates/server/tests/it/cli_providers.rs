use std::path::{Path, PathBuf};

use reqwest::Method;
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::Value;

use crate::support::{self, signed};

fn write_exec_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
    }
    path
}

#[tokio::test]
async fn detects_local_provider_clis_and_refreshes_subscription_quotas() {
    let home = tempfile::tempdir().expect("tempdir");
    let bin_dir = home.path().join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create bin");

    write_exec_script(
        &bin_dir,
        "codex",
        r#"
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.166.0"
  exit 0
fi
if [ "$1" = "login" ] && [ "$2" = "status" ]; then
  echo "Logged in using ChatGPT"
  exit 0
fi
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"initialize"'*)
        echo '{"id":1,"result":{"serverInfo":{"name":"codex"}}}'
        ;;
      *'"model/list"'*)
        echo '{"id":2,"result":{"data":[{"id":"gpt-6-luna","isDefault":true},{"id":"gpt-6.2-sol","displayName":"GPT 6.2 Sol","hidden":false}]}}'
        exit 0
        ;;
      *'"account/rateLimits/read"'*)
        echo '{"id":2,"result":{"rateLimits":{"limitId":"codex","planType":"plus","primary":{"usedPercent":82,"windowDurationMins":300,"resetsAt":1800000000},"secondary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":1800500000},"credits":{"hasCredits":true,"unlimited":false,"balance":"125.5"}}}}'
        exit 0
        ;;
    esac
  done
  exit 0
fi
exit 1
"#,
    );

    write_exec_script(
        &bin_dir,
        "claude",
        r#"
if [ "$1" = "--version" ]; then
  echo "2.1.250 (Claude Code)"
  exit 0
fi
if [ "$1" = "auth" ] && [ "$2" = "status" ]; then
  echo '{"loggedIn":true,"authMethod":"claude.ai","email":"op@example.com","subscriptionType":"max","planTier":"max_5x"}'
  exit 0
fi
if [ "$1" = "--print" ]; then
  IFS= read -r line
  case "$line" in
    *'"control_request"'*)
      echo '{"type":"control_response","response":{"request_id":"rushdino_usage","subtype":"success","response":{"rate_limits_available":true,"subscription_type":"max","rate_limits":{"five_hour":{"utilization":12,"resets_at":"2026-12-03T11:00:00Z"},"seven_day":{"utilization":35,"resets_at":"2026-12-04T03:00:00Z"}}}}}'
      ;;
    *)
      echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Reply from Claude CLI"}}}'
      echo '{"type":"result","is_error":false,"result":"Reply from Claude CLI","usage":{"input_tokens":5,"output_tokens":4}}'
      ;;
  esac
  exit 0
fi
exit 1
"#,
    );

    write_exec_script(
        &bin_dir,
        "agy",
        r#"
if [ "$1" = "--version" ]; then
  echo "antigravity 2.0.0"
  exit 0
fi
if [ "$1" = "models" ]; then
  echo "Fetching available models..."
  echo "gemini-4-neon-high	Gemini 4 Neon (High)"
  echo "claude-opus-5-5-low	Claude Opus 5.5 (Low)"
  exit 0
fi
if [ "$1" = "usage" ]; then
  echo '{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.48,"reset_time":"2026-12-08T06:04:44Z"},{"id":"gemini-5h","window":"5h","remaining_fraction":0.96,"reset_time":"2026-12-03T11:02:34Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-5h","window":"5h","remaining_fraction":1.0,"reset_time":"1970-01-01T00:00:00Z"}]}]}}}'
  exit 0
fi
if [ "$1" = "--output-format" ]; then
  echo '{"event":"result","result":{"status":"SUCCESS","response":"Reply from Antigravity CLI","usage":{"input_tokens":6,"output_tokens":3,"total_tokens":9}}}'
  exit 0
fi
exit 1
"#,
    );

    write_exec_script(
        &bin_dir,
        "opencode",
        r#"
if [ "$1" = "--version" ]; then
  echo "opencode v2.1.1"
  exit 0
fi
if [ "$1" = "auth" ] && [ "$2" = "list" ]; then
  echo "No authenticated integrations"
  exit 0
fi
if [ "$1" = "models" ]; then
  exit 0
fi
exit 1
"#,
    );

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.local_clis.bin_dirs = vec![bin_dir];
    config.local_clis.home = Some(home.path().to_path_buf());
    config.local_clis.discover_system_paths = false;

    let credentials = CredentialsConfig {
        api_secret: Some("cli-providers-test-secret".to_owned()),
        ..Default::default()
    };

    let (app, _state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let server = signed::OwnedServer::start(app).await;
    let api = signed::Signed::new(server.base.clone(), "cli-providers-test-secret");

    let clis: Value = api.get("/api/providers/clis").await;
    let entries = clis.as_array().expect("cli providers array");
    assert_eq!(entries.len(), 4, "{clis}");

    let by_id = |id: &str| -> &Value {
        entries
            .iter()
            .find(|entry| entry["id"] == id)
            .expect("missing cli provider entry")
    };

    let codex = by_id("codex");
    assert_eq!(codex["authState"], "ready", "{codex}");
    assert_eq!(codex["version"], "codex-cli 0.166.0");
    assert_eq!(codex["models"][0]["id"], "gpt-6.2-sol");

    let claude = by_id("claude");
    assert_eq!(claude["authState"], "ready", "{claude}");
    assert_eq!(claude["account"], "op@example.com");
    assert_eq!(claude["plan"], "Max (5x)");

    let agy = by_id("antigravity");
    assert_eq!(agy["authState"], "ready", "{agy}");
    assert_eq!(agy["models"].as_array().unwrap().len(), 2);

    let opencode = by_id("opencode");
    assert_eq!(opencode["authState"], "needs_login", "{opencode}");

    let (refresh_status, refreshed) = api
        .call(Method::POST, "/api/providers/clis/refresh", None)
        .await;
    assert!(refresh_status.is_success(), "{refresh_status} {refreshed}");
    assert_eq!(refreshed.as_array().unwrap().len(), 4);

    let usage: Value = api.get("/api/providers/usage").await;
    let subs = usage.as_array().expect("usage array");
    assert_eq!(subs.len(), 3, "{usage}");

    let sub_by_id = |profile_id: &str| -> &Value {
        subs.iter()
            .find(|s| s["profileId"] == profile_id)
            .expect("missing cli subscription entry")
    };

    let agy_sub = sub_by_id("cli:antigravity");
    assert_eq!(agy_sub["status"], "available", "{agy_sub}");
    assert_eq!(agy_sub["provider"], "antigravity");
    assert_eq!(agy_sub["windows"].as_array().unwrap().len(), 3);
    assert_eq!(agy_sub["windows"][0]["label"], "Gemini · 5-hour");
    assert!(agy_sub["windows"][2]["resetsAt"].is_null());

    let codex_sub = sub_by_id("cli:codex");
    assert_eq!(codex_sub["status"], "available", "{codex_sub}");
    assert_eq!(codex_sub["planType"], "Plus");

    let claude_sub = sub_by_id("cli:claude");
    assert_eq!(claude_sub["status"], "available", "{claude_sub}");
    assert_eq!(claude_sub["windows"][0]["usedPercent"], 12.0);

    // Virtual CLI profiles are exposed by GET /api/profiles without persisting to config.toml
    let profiles: Value = api.get("/api/profiles").await;
    let profile_ids: Vec<&str> = profiles
        .as_array()
        .expect("profiles array")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert!(profile_ids.contains(&"cli:codex"), "{profiles}");
    assert!(profile_ids.contains(&"cli:claude"), "{profiles}");
    assert!(profile_ids.contains(&"cli:antigravity"), "{profiles}");
    assert!(
        !profile_ids.contains(&"cli:opencode"),
        "needs_login opencode should not be exposed as ready profile: {profiles}"
    );

    // Discovered model catalogs with x-rushdino-model-source: cli_discovery
    let http = reqwest::Client::new();
    for (profile_id, expected_model) in [
        ("cli:codex", "gpt-6.2-sol"),
        ("cli:antigravity", "gemini-4-neon-high"),
        ("cli:claude", "claude-opus-5-5"),
    ] {
        let path = format!("/api/providers/{profile_id}/models");
        let auth = api.authorization("GET", &path, b"");
        let resp = http
            .get(format!("{}{path}", server.base))
            .header("authorization", auth)
            .send()
            .await
            .expect("models request");
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get("x-rushdino-model-source")
                .and_then(|v| v.to_str().ok()),
            Some("cli_discovery")
        );
        let models: Value = resp.json().await.expect("models json");
        if profile_id == "cli:codex" {
            assert_eq!(models.as_array().unwrap().len(), 1);
            assert_eq!(
                models[0]["reasoning_efforts"],
                serde_json::json!(["low", "medium", "high", "xhigh", "max"])
            );
        }
        assert!(
            models
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == expected_model),
            "expected {expected_model} in {models}"
        );
    }

    // Running turns through Antigravity and Claude headless CLIs via POST /api/chat
    let (agy_status, agy_reply) = api
        .call(
            Method::POST,
            "/api/chat",
            Some(serde_json::json!({
                "message": "ping agy",
                "profile_id": "cli:antigravity",
                "model": "gemini-4-neon-high"
            })),
        )
        .await;
    assert_eq!(agy_status, reqwest::StatusCode::OK, "{agy_reply}");
    assert_eq!(agy_reply["content"], "Reply from Antigravity CLI");

    let (claude_status, claude_reply) = api
        .call(
            Method::POST,
            "/api/chat",
            Some(serde_json::json!({
                "message": "ping claude",
                "profile_id": "cli:claude",
                "model": "claude-opus-5-5"
            })),
        )
        .await;
    assert_eq!(claude_status, reqwest::StatusCode::OK, "{claude_reply}");
    assert_eq!(claude_reply["content"], "Reply from Claude CLI");

    // Starting sign-in must not remove the working CLI before the user finishes.
    let (create_status, created) = api
        .call(
            Method::POST,
            "/api/profiles",
            Some(serde_json::json!({
                "name": "ChatGPT OAuth",
                "provider_kind": "openai",
                "auth_method": "oauth"
            })),
        )
        .await;
    assert_eq!(create_status, reqwest::StatusCode::OK);
    let profiles_after: Value = api.get("/api/profiles").await;
    let ids_after: Vec<&str> = profiles_after
        .as_array()
        .expect("profiles array")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert!(
        ids_after.contains(&"cli:codex"),
        "pending OAuth should keep Codex available: {profiles_after}"
    );
    assert!(ids_after.contains(&"cli:claude"));
    assert!(ids_after.contains(&"cli:antigravity"));

    // Only a connected subscription takes over the default model list.
    let id = created["id"].as_str().unwrap();
    let path = home.path().join("credentials.toml");
    let mut credentials = CredentialsConfig::load_from_path(&path).unwrap();
    credentials
        .profiles
        .entry(id.into())
        .or_default()
        .access_token = Some("fixture".into());
    credentials.save_to_path(&path).unwrap();
    let result = api.get("/api/profiles").await;
    let connected = result.as_array().expect("profiles array");
    assert!(connected.iter().any(|p| p["id"] == id));
    assert!(!connected.iter().any(|p| p["id"] == "cli:codex"));
    assert!(connected.iter().any(|p| p["id"] == "cli:claude"));
}
