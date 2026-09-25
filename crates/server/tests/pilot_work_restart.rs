#[path = "support/pilot_work.rs"]
mod fixture;
use fixture::*;
use rushdino_common::AppConfig;
use serde_json::Value;
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server {
    child: Child,
    url: String,
}
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Server {
    async fn start(home: &Path, mut cfg: AppConfig, secret: &str) -> Self {
        rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        cfg.host = "127.0.0.1".into();
        cfg.port = listener.local_addr().unwrap().port();
        cfg.save_to_path(&home.join("config.toml")).unwrap();
        credentials(secret)
            .save_to_path(&home.join("credentials.toml"))
            .unwrap();
        drop(listener);
        let log = std::fs::File::create(home.join(format!("server-{}.log", cfg.port))).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_rushdino-server"))
            .env_clear()
            .env("HOME", home)
            .env("RUSHDINO_HOME", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            url: format!("http://127.0.0.1:{}", cfg.port),
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            assert!(server.child.try_wait().unwrap().is_none(), "server exited");
            if client
                .get(format!("{}/healthz", server.url))
                .send()
                .await
                .is_ok()
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "server startup timed out"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        server
    }
    async fn request(&self, method: &str, path: &str, body: Value, secret: &str) -> (u16, Value) {
        let bytes = if body.is_null() {
            vec![]
        } else {
            serde_json::to_vec(&body).unwrap()
        };
        let r = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .request(method.parse().unwrap(), format!("{}{path}", self.url))
            .header("content-type", "application/json")
            .header("authorization", auth(method, path, &bytes, secret))
            .body(bytes)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        let bytes = r.bytes().await.unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::json!({"raw": String::from_utf8_lossy(&bytes)}));
        (status, body)
    }
}

#[tokio::test]
async fn killed_server_reopens_work_and_rotated_auth_replays_original_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let mut cfg = config(home.path());
    let server = Server::start(home.path(), cfg.clone(), SECRET).await;
    let command = envelope();
    let (s, receipt) = server
        .request("POST", "/api/orchestration/works", command.clone(), SECRET)
        .await;
    assert_eq!(s, 202, "{receipt}");
    let path = format!(
        "/api/orchestration/works/{}",
        command["workId"].as_str().unwrap()
    );
    let (s, before) = server.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(s, 200);
    // SIGKILL via Child::kill: no graceful shutdown or flush hook may be required.
    drop(server);
    cfg.orchestration.pilot.as_mut().unwrap().budgets[0].max_tokens = 2000;
    cfg.orchestration.pilot.as_mut().unwrap().budgets[0].max_wall_time_seconds = 1200;
    let rotated = "new-work-fixture-credential-not-real";
    let server = Server::start(home.path(), cfg, rotated).await;
    for (method, p, body) in [
        (
            "POST",
            "/api/orchestration/works".to_owned(),
            command.clone(),
        ),
        ("GET", path.clone(), Value::Null),
        (
            "GET",
            format!("{path}/commands/{}", command["commandId"].as_str().unwrap()),
            Value::Null,
        ),
    ] {
        let (s, _) = server.request(method, &p, body, SECRET).await;
        assert_eq!(s, 401);
    }
    let (s, replayed) = server
        .request("POST", "/api/orchestration/works", command, rotated)
        .await;
    assert_eq!(s, 200, "{replayed}");
    assert_eq!(replayed["receipt"], receipt["receipt"]);
    assert_eq!(replayed["replayed"], true);
    let (s, after) = server.request("GET", &path, Value::Null, rotated).await;
    assert_eq!(s, 200, "{after}");
    for key in [
        "deadline",
        "policySnapshot",
        "baseCommit",
        "createdAt",
        "workVersion",
        "eventCursor",
        "budget",
    ] {
        assert_eq!(after[key], before[key], "{key}");
    }
    let (s, events) = server
        .request(
            "GET",
            &format!("{path}/events?after=0&limit=200"),
            Value::Null,
            rotated,
        )
        .await;
    assert_eq!(s, 200);
    assert_eq!(events["items"].as_array().unwrap().len(), 1);
    assert_eq!(events["nextCursor"], before["eventCursor"]);
}

#[tokio::test]
async fn secondary_inspection_server_cannot_advance_work_deadlines() {
    let home = tempfile::tempdir().unwrap();
    let mut cfg = config(home.path());
    cfg.orchestration.pilot.as_mut().unwrap().budgets[0].max_wall_time_seconds = 3;
    let primary = Server::start(home.path(), cfg.clone(), SECRET).await;
    let command = envelope();
    let (s, admitted) = primary
        .request("POST", "/api/orchestration/works", command.clone(), SECRET)
        .await;
    assert_eq!(s, 202, "{admitted}");
    let secondary = Server::start(home.path(), cfg.clone(), SECRET).await;
    let (_, status) = secondary
        .request("GET", "/api/orchestration/status", Value::Null, SECRET)
        .await;
    assert_eq!(status["execution_enabled"], false);
    assert_eq!(status["execution_reason"], "pilot_dispatcher_owned");
    // Keep the inspection process alive alone: it must neither claim ownership
    // nor enforce deadlines when the original authority disappears.
    drop(primary);
    tokio::time::sleep(Duration::from_millis(3100)).await;
    let path = format!(
        "/api/orchestration/works/{}",
        command["workId"].as_str().unwrap()
    );
    let (s, observed) = secondary.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(s, 200, "{observed}");
    assert_eq!(observed["state"], "waiting_for_connection");
    assert_eq!(observed["eventCursor"], 1);
    let primary = Server::start(home.path(), cfg, SECRET).await;
    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        let state: String =
            sqlx::query_scalar("SELECT state FROM orchestration_works WHERE work_id=?")
                .bind(command["workId"].as_str().unwrap())
                .fetch_one(&pool)
                .await
                .unwrap();
        if state == "failed" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "authority deadline worker stalled"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    // Both GETs now project the already-persisted transition without driving it.
    let (_, advanced) = primary.request("GET", &path, Value::Null, SECRET).await;
    assert_eq!(advanced["state"], "failed");
    assert_eq!(advanced["eventCursor"], 2);
    let (_, observed) = secondary.request("GET", &path, Value::Null, SECRET).await;
    for key in ["state", "reason", "eventCursor", "workVersion", "updatedAt"] {
        assert_eq!(observed[key], advanced[key], "{key}");
    }
}
