//! `/api/coding-agents` against a fixture home and bin dir: signed-in,
//! signed-out, hanging, non-executable, and missing agents.
//! Writes the response to `$CARGO_TARGET_TMPDIR/coding_agents.json`.
use crate::support;

use std::{os::unix::fs::PermissionsExt, path::Path, sync::Arc, time::Instant};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Extension,
};
use rushdino_server::coding_agents::CodingAgentProbe;
use serde_json::Value;
use tower::util::ServiceExt;

fn write_script(dir: &Path, name: &str, body: &str, mode: u32) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

fn agent<'a>(agents: &'a [Value], id: &str) -> &'a Value {
    agents
        .iter()
        .find(|agent| agent["id"] == id)
        .unwrap_or_else(|| panic!("{id} missing from {agents:?}"))
}

#[tokio::test]
async fn coding_agents_reports_install_and_sign_in_state() {
    let rushdino_home = tempfile::tempdir().expect("rushdino home");
    let user_home = tempfile::tempdir().expect("user home");
    let bin = tempfile::tempdir().expect("bin dir");

    write_script(bin.path(), "claude", "echo '2.1.0 (Claude Code)'", 0o755);
    std::fs::create_dir_all(user_home.path().join(".claude")).unwrap();
    std::fs::write(user_home.path().join(".claude/.credentials.json"), "{}").unwrap();
    write_script(bin.path(), "codex", "echo; echo 'codex-cli 0.1.0'", 0o755);
    write_script(bin.path(), "cursor-agent", "echo 2025.09.18", 0o755);
    write_script(bin.path(), "opencode", "sleep 30", 0o755);
    write_script(bin.path(), "gemini", "echo 0.30.0", 0o644);

    let probe = CodingAgentProbe {
        home: user_home.path().to_path_buf(),
        search_dirs: vec![user_home.path().join("missing"), bin.path().to_path_buf()],
        keychain: false,
    };
    let app = support::create_test_app(rushdino_home.path(), Vec::new())
        .await
        .layer(Extension(Arc::new(probe)));

    let started = Instant::now();
    let response = app
        .oneshot(
            Request::get("/api/coding-agents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("request");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        started.elapsed().as_secs() < 10,
        "a hanging --version must time out"
    );
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
            .expect("json");
    let agents = body.as_array().expect("array");

    let claude = agent(agents, "claude-code");
    assert_eq!(claude["status"], "connected");
    assert_eq!(claude["version"], "2.1.0 (Claude Code)");
    assert_eq!(
        claude["path"],
        bin.path().join("claude").display().to_string()
    );

    let codex = agent(agents, "codex");
    assert_eq!(codex["status"], "signed_out");
    assert_eq!(codex["version"], "codex-cli 0.1.0");

    assert_eq!(agent(agents, "cursor-agent")["status"], "signed_out");

    let opencode = agent(agents, "opencode");
    assert_eq!(opencode["status"], "signed_out");
    assert!(opencode["version"].is_null());

    let gemini = agent(agents, "gemini-cli");
    assert_eq!(gemini["status"], "not_installed");
    assert!(gemini["path"].is_null());

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("coding_agents.json");
    std::fs::write(&path, serde_json::to_string_pretty(&body).unwrap()).expect("write artifact");
}
