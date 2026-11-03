//! Native Windows subprocess smoke test; never installs a task or changes PATH.
#![cfg(windows)]

use rushdino_common::{init, AppConfig};
use serde_json::Value;
use std::{
    process::{Child, Command, Stdio},
    time::Duration,
};

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[tokio::test]
async fn native_server_initializes_serves_cli_and_reopens_after_graceful_stop() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("Dino native home");
    init::ensure_rushdino_dir_at(&home).unwrap();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    config.host = "127.0.0.1".into();
    config.port = listener.local_addr().unwrap().port();
    drop(listener);
    config.profiles.clear();
    config.web.enabled = true;
    config.web.host = "127.0.0.1".into();
    config.web.port = 0;
    config.environments.proxy_enabled = false;
    config.save_to_path(&home.join("config.toml")).unwrap();
    let client = reqwest::Client::new();
    let mut healths = Vec::new();
    for _ in 0..2 {
        let log = std::fs::File::create(home.join("native-test.log")).unwrap();
        let mut child = ChildGuard(
            Command::new(env!("CARGO_BIN_EXE_rushdino"))
                .args(["start", "--foreground"])
                .env("RUSHDINO_HOME", &home)
                .env("RUSHDINO_NATIVE_SERVICE", "1")
                .stdin(Stdio::null())
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let health = loop {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "server exited: {}",
                std::fs::read_to_string(home.join("native-test.log")).unwrap()
            );
            if let Ok(response) = client
                .get(format!("http://127.0.0.1:{}/healthz", config.port))
                .send()
                .await
            {
                if let Ok(body) = response.json::<Value>().await {
                    if body["status"] == "ok" {
                        break body;
                    }
                }
            }
            assert!(tokio::time::Instant::now() < deadline, "startup timed out");
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert_eq!(health["automatic_updates_supported"], false);
        healths.push(serde_json::json!({"status": health["status"], "version": health["version"]}));
        let output = Command::new(env!("CARGO_BIN_EXE_rushdino"))
            .args(["machine", "status", "--json"])
            .env("RUSHDINO_HOME", &home)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::create_dir_all(home.join("service")).unwrap();
        std::fs::write(home.join("service/stop-request"), "stop").unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "graceful stop timed out"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!home.join("service/stop-request").exists());
    }
    let evidence = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("windows_native");
    std::fs::create_dir_all(&evidence).unwrap();
    std::fs::write(
        evidence.join("startup.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"bootAndReopen":healths,"gracefulStop":true}),
        )
        .unwrap(),
    )
    .unwrap();
}
