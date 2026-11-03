//! Automatic update CLI and managed-service integration coverage.
//!
//! All subprocesses use disposable homes. These tests never request release
//! checks, so they do not contact the release service. Each test writes
//! repeatable evidence under `$CARGO_TARGET_TMPDIR/automatic_updates_*`.
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use crate::support::{cli, free_port, write_evidence, write_home, Http};
use serde_json::{json, Value};
use sqlx::Connection;

const SECRET: &str = "automatic-updates-test-secret";

struct ChildGuard(Child);

impl ChildGuard {
    fn spawn(home: &Path, args: &[&str]) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_rushdino"))
            .env("RUSHDINO_HOME", home)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn rushdino subprocess");
        Self(child)
    }

    fn stop(&mut self) {
        if self.0.try_wait().expect("poll child").is_some() {
            return;
        }
        #[cfg(unix)]
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM);
        }
        #[cfg(not(unix))]
        self.0.kill().expect("stop child");
        let deadline = Instant::now() + Duration::from_secs(45);
        while Instant::now() < deadline {
            if self.0.try_wait().expect("poll child").is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
        panic!("rushdino child did not stop gracefully");
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            #[cfg(unix)]
            unsafe {
                libc::kill(self.0.id() as i32, libc::SIGTERM);
            }
            #[cfg(not(unix))]
            let _ = self.0.kill();
            let deadline = Instant::now() + Duration::from_secs(45);
            while Instant::now() < deadline {
                if self.0.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

async fn wait_for_health(port: u16, validation: bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let client = reqwest::Client::new();
    loop {
        let response = client
            .get(format!("http://127.0.0.1:{port}/healthz"))
            .send()
            .await;
        if let Ok(response) = response {
            let status = response.status();
            let body = response.json::<Value>().await.unwrap_or(Value::Null);
            if status == 200 && body["status"] == "ok" {
                assert_eq!(
                    body["update_validation"].as_bool().unwrap_or(false),
                    validation,
                    "{body}"
                );
                return body;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy on port {port}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn insert_running_dream(database: &Path, id: &str) -> Result<(), sqlx::Error> {
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(database),
    )
    .await?;
    sqlx::query("INSERT INTO dream_runs (id,scope,trigger,status,started_at) VALUES (?, 'global', 'manual', 'running', 'test')")
        .bind(id)
        .execute(&mut connection)
        .await?;
    sqlx::query("UPDATE dream_runs SET status='completed', finished_at='test' WHERE id=?")
        .bind(id)
        .execute(&mut connection)
        .await?;
    connection.close().await
}

#[tokio::test]
async fn update_modes_persist_and_managed_server_closes_and_reopens_admission() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let port = free_port();
    let config = write_home(home, port, SECRET, None);
    let http = Http::new(port, Some(SECRET));

    let mut modes = Vec::new();
    for mode in ["download", "auto", "off"] {
        let result = cli(home, &["updates", "mode", mode]).await;
        assert_eq!(result.code, 0, "{}", result.stderr);
        let status = cli(home, &["updates", "status"]).await;
        assert_eq!(status.code, 0, "{}", status.stderr);
        assert!(
            status.stdout.contains(&format!("mode: {mode}")),
            "{}",
            status.stdout
        );
        modes.push(json!({"set": mode, "status": status.stdout.trim()}));
    }

    let mut managed = ChildGuard::spawn(home, &["start", "--managed"]);
    let health = wait_for_health(port, false).await;
    assert_eq!(health["managed_service"], true, "{health}");
    assert_eq!(
        health["automatic_updates_supported"], false,
        "development executable must never replace itself"
    );
    let (status, error) = http.post("/api/version/upgrade", &json!({})).await;
    assert!(
        !(200..300).contains(&status),
        "unsupported install was queued: {error}"
    );
    assert!(!home.join("updates/apply-request").exists());
    assert!(health["version"].as_str().is_some(), "{health}");

    let (status, readiness) = http.post("/api/version/prepare", &json!({})).await;
    assert_eq!(status, 200, "{readiness}");
    assert_eq!(readiness["ready"], true, "{readiness}");
    assert_eq!(readiness["busy"], json!([]), "{readiness}");
    assert_eq!(wait_for_health(port, false).await["maintenance"], true);
    let refused = insert_running_dream(&config.db_path, "blocked-dream")
        .await
        .expect_err("maintenance lease must block durable work admission");
    assert!(
        refused.to_string().contains("update_maintenance"),
        "{refused}"
    );

    let (cancel_status, cancel) = http.post("/api/version/cancel", &json!({})).await;
    assert_eq!(cancel_status, 200, "{cancel}");
    assert_eq!(cancel["status"], "cancelled", "{cancel}");
    assert_eq!(wait_for_health(port, false).await["maintenance"], false);
    insert_running_dream(&config.db_path, "admitted-dream")
        .await
        .expect("valid durable work admission after cancel");

    write_evidence(
        "automatic_updates_admission",
        &json!({"modes": modes, "health": health, "prepare": readiness, "cancel": cancel, "blockedInsert": refused.to_string(), "postCancelInsert": "completed"}),
        &[],
        "cargo test -p rushdino-cli --test it automatic_updates::update_modes_persist_and_managed_server_closes_and_reopens_admission -- --exact",
        &[],
    );

    managed.stop();
}

#[tokio::test]
async fn hidden_validation_server_is_health_only_and_respects_both_listener_ports() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let api_port = free_port();
    let web_port = free_port();
    let mut config = write_home(home, api_port, SECRET, None);
    config.web.enabled = true;
    config.web.host = "127.0.0.1".to_owned();
    config.web.port = web_port;
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    let http = Http::new(api_port, None);
    let _web_reservation = std::net::TcpListener::bind(("127.0.0.1", web_port))
        .expect("configured web port is available");
    drop(_web_reservation);

    let mut validation = ChildGuard::spawn(home, &["updates", "validate-server"]);
    let health = wait_for_health(api_port, true).await;
    assert!(health["version"].as_str().is_some(), "{health}");
    let (status, body) = http.get("/api/runs").await;
    assert_eq!(
        status, 404,
        "validation process must expose no application routes: {body}"
    );
    // A second process attempting the configured web listener must fail while
    // validation is alive, proving that listener is reserved too.
    assert!(std::net::TcpListener::bind(("127.0.0.1", web_port)).is_err());
    validation.stop();
    write_evidence(
        "automatic_updates_validation",
        &json!({"health": health, "applicationRouteStatus": status, "configuredWebListenerBound": true}),
        &[],
        "cargo test -p rushdino-cli --test it automatic_updates::hidden_validation_server_is_health_only_and_respects_both_listener_ports -- --exact",
        &[],
    );
}

#[tokio::test]
async fn update_probe_migrates_a_disposable_database_clone_only() {
    let home_dir = tempfile::tempdir().expect("home");
    let home = home_dir.path();
    let config = write_home(home, free_port(), SECRET, None);
    let pool = rushdino_common::db::open_and_migrate(&config.db_path)
        .await
        .expect("create configured database");
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&pool)
        .await
        .expect("checkpoint fixture before comparing database bytes");
    pool.close().await;
    let original = rushdino_common::digest::sha256_hex(
        std::fs::read(&config.db_path).expect("read configured database"),
    );
    let clone = home.join("probe-copy.db");
    std::fs::write(&clone, []).expect("create disposable empty database");

    let result = cli(
        home,
        &["updates", "probe", "--database", clone.to_str().unwrap()],
    )
    .await;
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert_eq!(
        rushdino_common::digest::sha256_hex(
            std::fs::read(&config.db_path).expect("configured db unchanged"),
        ),
        original
    );
    write_evidence(
        "automatic_updates_probe",
        &json!({"probeExitCode": result.code, "configuredDatabaseUnchanged": true}),
        &[],
        "cargo test -p rushdino-cli --test it automatic_updates::update_probe_migrates_a_disposable_database_clone_only -- --exact",
        &[],
    );
}
