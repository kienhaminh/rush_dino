use axum::serve;
use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use rushdino_server::build_app;
use serde_json::json;
use std::{path::Path, process::Command, sync::Arc};
use tokio::{net::TcpListener, task::JoinHandle};

pub const SECRET: &str = "fixture-only-real-work-secret";

pub struct Server {
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    pub async fn start(home: &Path) -> Self {
        init::ensure_rushdino_dir_at(home).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut config = active_config(home);
        config.port = port;
        let credentials = CredentialsConfig {
            api_secret: Some(SECRET.into()),
            ..Default::default()
        };
        let config_path = home.join("config.toml");
        let credentials_path = home.join("credentials.toml");
        config.save_to_path(&config_path).unwrap();
        credentials.save_to_path(&credentials_path).unwrap();
        let pool = Arc::new(db::init_pool(&home.join("data.db")).await.unwrap());
        db::run_migrations(pool.as_ref()).await.unwrap();
        let app = build_app(
            Arc::new(config),
            Arc::new(credentials),
            config_path,
            credentials_path,
            pool,
        )
        .await
        .unwrap();
        let task = tokio::spawn(async move {
            serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        Self { task }
    }
}

fn active_config(home: &Path) -> AppConfig {
    let repo = home.join("repository");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(&repo)
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "--quiet", "-b", "dev"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "base",
    ]);

    let mut config = AppConfig::default();
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.security.hmac_auth_enabled = true;
    config.gateway.telegram.enabled = false;
    config.knowledge_graph.enabled = false;
    config.orchestration = serde_json::from_value(json!({"pilot": {
        "version": 1, "enabled": true, "exclusive": true, "test_mode": true,
        "workspaces": [{"id": "fixture", "root": repo.canonicalize().unwrap(),
            "allowed_base_refs": ["dev"], "editable_paths": ["src"],
            "tests": [{"id": "unit", "argv": ["never-launch"], "cwd": ".", "allowed_env_names": []}],
            "required_toolchains": [], "required_inputs": [], "scope_id": "local",
            "budget_id": "small", "connection_profile_ids": ["fake"]}],
        "scopes": [{"id": "local", "allowed_operations": ["read", "edit", "test"],
            "allowed_tools": ["shell"], "network_policy": {"mode": "denied"}}],
        "budgets": [{"id": "small", "max_attempts": 4, "max_tokens": 1000,
            "max_wall_time_seconds": 600, "max_planning_attempts": 2,
            "max_active_processes": 1, "max_plan_nodes": 16,
            "max_output_bytes": 1000000, "max_artifact_bytes": 10000000}],
        "connection_profiles": [{"kind": "fake", "id": "fake"}]
    }}))
    .unwrap();
    config.host = "127.0.0.1".into();
    config
}
