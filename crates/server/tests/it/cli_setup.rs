//! A desktop on another machine signs the server's coding agent CLIs in through the server
//! (docs/features/desktop-app.md, Working with a server elsewhere).
//!
//! Failure modes this guards:
//! - the sign-in runs a CLI other than the one RushDino found, or under another HOME;
//! - Claude Code's pasted code never reaches the CLI;
//! - a CLI with no sign-in RushDino can relay starts anyway, or an unknown one is accepted.
use std::path::Path;

use reqwest::{Method, StatusCode};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

use crate::support::{self, signed};

fn write_exec_script(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
    }
}

async fn wait_for(api: &signed::Signed, id: &str, state: &str) -> Value {
    for _ in 0..200 {
        let view = api.get(&format!("/api/providers/clis/setup/{id}")).await;
        if view["state"] == state {
            return view;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("never reached {state}");
}

#[tokio::test]
async fn signs_in_the_servers_clis_through_the_page_the_desktop_opens() {
    let home = tempfile::tempdir().expect("tempdir");
    let bin_dir = home.path().join("bin");
    std::fs::create_dir_all(&bin_dir).expect("create bin");
    write_exec_script(
        &bin_dir,
        "codex",
        r#"
[ "$1 $2" = "login --device-auth" ] || exit 2
echo "1. Open this link in your browser and sign in to your account"
echo "   https://auth.openai.com/codex/device"
echo "2. Enter this one-time code (expires in 15 minutes)"
echo "   WXYZ-12345"
while [ ! -f "$HOME/approved" ]; do sleep 0.05; done
"#,
    );
    write_exec_script(
        &bin_dir,
        "claude",
        r#"
[ "$1 $2 $3" = "auth login --claudeai" ] || exit 2
echo "If the browser didn't open, visit:"
echo "https://claude.ai/oauth/authorize?state=s1"
printf 'Paste code here if prompted > '
read code
[ "$code" = "pasted#s1" ] && echo "$code" > "$HOME/claude-signed-in"
"#,
    );
    write_exec_script(&bin_dir, "agy", "exit 0");

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.local_clis.bin_dirs = vec![bin_dir];
    config.local_clis.home = Some(home.path().to_path_buf());
    config.local_clis.discover_system_paths = false;
    let credentials = CredentialsConfig {
        api_secret: Some("cli-setup-test-secret".to_owned()),
        ..Default::default()
    };
    let (app, _state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let server = signed::OwnedServer::start(app).await;
    let api = signed::Signed::new(server.base.clone(), "cli-setup-test-secret");

    let codex = api
        .post("/api/providers/clis/codex/sign-in", json!({}))
        .await;
    let id = codex["id"].as_str().expect("id").to_owned();
    let waiting = wait_for(&api, &id, "waiting").await;
    assert_eq!(waiting["url"], "https://auth.openai.com/codex/device");
    assert_eq!(waiting["code"], "WXYZ-12345");
    assert_eq!(waiting["asksForCode"], false);
    std::fs::write(home.path().join("approved"), "").expect("approve");
    wait_for(&api, &id, "done").await;

    let claude = api
        .post("/api/providers/clis/claude/sign-in", json!({}))
        .await;
    let id = claude["id"].as_str().expect("id").to_owned();
    let waiting = wait_for(&api, &id, "waiting").await;
    assert_eq!(waiting["url"], "https://claude.ai/oauth/authorize?state=s1");
    assert_eq!(waiting["asksForCode"], true);
    let sent = api
        .post(
            &format!("/api/providers/clis/setup/{id}/code"),
            json!({ "code": "pasted#s1" }),
        )
        .await;
    assert_eq!(sent["state"], "running");
    wait_for(&api, &id, "done").await;
    assert_eq!(
        std::fs::read_to_string(home.path().join("claude-signed-in")).expect("signed in"),
        "pasted#s1\n"
    );

    let (status, body) = api
        .call(
            Method::POST,
            "/api/providers/clis/antigravity/sign-in",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = api
        .call(
            Method::POST,
            "/api/providers/clis/opencode/sign-in",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "opencode is not installed");
    let (status, _) = api
        .call(
            Method::POST,
            "/api/providers/clis/bash/install",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = api
        .call(Method::DELETE, "/api/providers/clis/setup/nope", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
