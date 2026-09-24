//! Real server + subprocess CLI checks, using only fixture credentials.
#[path = "../../server/tests/support/mod.rs"]
mod support;

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, process::Command, task::JoinHandle};

const SECRET: &str = "fixture-only-operator-secret";

struct Server {
    url: String,
    task: JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn config(home: &Path) -> AppConfig {
    std::fs::create_dir_all(home.join("repository")).unwrap();
    assert!(std::process::Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["init", "--quiet"])
        .arg(home.join("repository"))
        .status()
        .unwrap()
        .success());
    let root = home.join("repository").canonicalize().unwrap();
    let mut config = AppConfig::default();
    config.host = "127.0.0.1".into();
    config.security.hmac_auth_enabled = true;
    config.gateway.telegram.enabled = false;
    config.knowledge_graph.enabled = false;
    config.orchestration = serde_json::from_value(json!({"pilot": {
        "version": 1, "enabled": false, "exclusive": false, "test_mode": true,
        "workspaces": [{"id": "fixture", "root": root, "allowed_base_refs": ["dev"],
            "editable_paths": ["src"], "tests": [{"id": "unit", "argv": ["never-launch-this-program"], "cwd": ".", "allowed_env_names": ["PATH"]}],
            "required_toolchains": [], "required_inputs": [], "scope_id": "local", "budget_id": "small", "connection_profile_ids": ["fake"]}],
        "scopes": [{"id": "local", "allowed_operations": ["read", "edit", "test"], "allowed_tools": ["shell"], "network_policy": {"mode": "denied"}}],
        "budgets": [{"id": "small", "max_attempts": 2, "max_tokens": 1000, "max_wall_time_seconds": 60,
            "max_planning_attempts": 1, "max_active_processes": 1, "max_plan_nodes": 8,
            "max_output_bytes": 100000, "max_artifact_bytes": 100000, "max_cost_usd": null}],
        "connection_profiles": [{"kind": "fake", "id": "fake"}]
    }})).unwrap();
    config
}

async fn start(home: &Path, mut config: AppConfig, secret: &str) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    config.port = addr.port();
    let credentials = CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    };
    let app = support::build_test_app(home, config, credentials).await;
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Server {
        url: format!("http://{addr}"),
        task,
    }
}

fn signed(secret: &str, method: &str, path: &str, body: &[u8], nonce: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let secret = hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec());
    let sig = compute_hmac(&secret, &canonical_message(now, nonce, method, path, body));
    format!("HMAC-SHA256 {now}.{nonce}.{sig}")
}

async fn request(
    server: &Server,
    secret: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> reqwest::Response {
    use rand::Rng;
    let bytes = body
        .as_ref()
        .map(|v| serde_json::to_vec(v).unwrap())
        .unwrap_or_default();
    let nonce = format!("{:032x}", rand::rng().random::<u128>());
    let mut req = reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{}{path}", server.url))
        .header(
            "Authorization",
            signed(secret, method, path, &bytes, &nonce),
        );
    if body.is_some() {
        req = req.header("content-type", "application/json").body(bytes);
    }
    req.send().await.unwrap()
}

async fn cli(home: &Path, action: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rushdino"))
        .args(["orchestration", action])
        .env_clear()
        .env("RUSHDINO_HOME", home)
        .env("HOME", home)
        .output()
        .await
        .unwrap()
}

#[tokio::test]
async fn signed_cli_profiles_and_status_work_without_provider_and_do_not_expose_secrets() {
    let home = tempfile::tempdir().unwrap();
    let server = start(home.path(), config(home.path()), SECRET).await;
    for action in ["profiles", "status", "profiles"] {
        let output = cli(home.path(), action).await;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let rendered = String::from_utf8(output.stdout).unwrap();
        let value: Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(value["status"], "setup_only");
        assert_eq!(value["execution_enabled"], false);
        assert_eq!(value["connection_readiness"], "not_probed");
        assert!(!rendered.contains(SECRET));
        assert!(!rendered.contains("never-launch-this-program"));
        assert!(!rendered.contains(home.path().to_str().unwrap()));
        if action == "profiles" {
            assert_eq!(value["connections"][0]["kind"], "fake");
        }
    }
    let invalid_work = request(
        &server,
        SECRET,
        "POST",
        "/api/orchestration/works",
        Some(json!({})),
    )
    .await;
    assert_eq!(invalid_work.status(), 422);
    assert_eq!(
        invalid_work.json::<Value>().await.unwrap()["error"],
        "invalid_work_envelope"
    );
}

#[tokio::test]
async fn hmac_rejects_unsigned_forged_wrong_secret_and_replayed_requests() {
    let home = tempfile::tempdir().unwrap();
    let server = start(home.path(), config(home.path()), SECRET).await;
    let client = reqwest::Client::new();
    let path = "/api/orchestration/profiles";
    for path in [path, "/api/config", "/api/credentials", "/api/providers"] {
        let response = client
            .get(format!("{}{path}", server.url))
            .header("x-operator-id", "forged")
            .header("x-test-identity", "operator")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
    }
    assert_eq!(
        request(&server, "wrong-secret", "GET", path, None)
            .await
            .status(),
        401
    );
    let auth = signed(SECRET, "GET", path, b"", "same-nonce");
    assert_eq!(
        client
            .get(format!("{}{path}", server.url))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{}{path}", server.url))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // Signed request authority is server-owned even when an actor field claims another user.
    let response = request(
        &server,
        SECRET,
        "GET",
        path,
        Some(json!({"actor": "forged"})),
    )
    .await;
    let value: Value = response.json().await.unwrap();
    assert_ne!(value["operator_id"], "forged");
}

#[tokio::test]
async fn privileged_inputs_require_restart_and_rotation_preserves_operator_identity() {
    let home = tempfile::tempdir().unwrap();
    let cfg = config(home.path());
    let server = start(home.path(), cfg.clone(), SECRET).await;
    let before: Value = request(&server, SECRET, "GET", "/api/orchestration/status", None)
        .await
        .json()
        .await
        .unwrap();
    for (path, patch) in [
        (
            "/api/config",
            json!({"security": {"hmac_auth_enabled": false}}),
        ),
        (
            "/api/config",
            json!({"orchestration": {"pilot": {"enabled": true}}}),
        ),
        ("/api/config", json!({"orchestration": {"pilot": null}})),
        (
            "/api/credentials",
            json!({"api_secret": "replacement-secret"}),
        ),
        ("/api/credentials", json!({"api_secret": null})),
    ] {
        let response = request(&server, SECRET, "PATCH", path, Some(patch)).await;
        assert_eq!(response.status(), 409);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"],
            "pilot_restart_required"
        );
    }
    assert_eq!(
        request(
            &server,
            SECRET,
            "PATCH",
            "/api/credentials",
            Some(json!({"api_secret": "***"}))
        )
        .await
        .status(),
        200
    );
    assert_eq!(
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap()
            .api_secret
            .as_deref(),
        Some(SECRET)
    );
    assert!(
        AppConfig::load_from_path(&home.path().join("config.toml"))
            .unwrap()
            .security
            .hmac_auth_enabled
    );
    drop(server);
    // Trusted local update while stopped. Hex decoding matches CLI and server.
    let rotated = "abcdef0123456789abcdef0123456789";
    let server = start(home.path(), cfg, rotated).await;
    assert_eq!(
        request(&server, SECRET, "GET", "/api/orchestration/status", None)
            .await
            .status(),
        401
    );
    let after: Value = request(&server, rotated, "GET", "/api/orchestration/status", None)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(before["operator_id"], after["operator_id"]);
    assert!(cli(home.path(), "profiles").await.status.success());
}

#[tokio::test]
async fn invalid_setup_returns_typed_errors_without_echoing_values() {
    let home = tempfile::tempdir().unwrap();
    let mut cfg = config(home.path());
    let pilot = cfg.orchestration.pilot.as_mut().unwrap();
    pilot.workspaces[0].root = home.path().join("missing-sensitive-path");
    pilot.workspaces[0].scope_id = "missing-profile".into();
    pilot.budgets[0].max_attempts = 0;
    pilot.test_mode = false;
    let server = start(home.path(), cfg, SECRET).await;
    let response = request(&server, SECRET, "GET", "/api/orchestration/profiles", None).await;
    assert_eq!(response.status(), 422);
    let value: Value = response.json().await.unwrap();
    assert_eq!(value["error"], "pilot_setup_invalid");
    for code in [
        "path_not_found",
        "missing_reference",
        "invalid_budget",
        "fake_requires_test_mode",
    ] {
        assert!(
            value["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["code"] == code),
            "{value}"
        );
    }
    assert!(!value.to_string().contains("missing-sensitive-path"));
    assert!(!cli(home.path(), "profiles").await.status.success());
}

#[tokio::test]
async fn configured_provider_inspection_never_performs_inference() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = config(home.path());
    cfg.profiles = vec![ProviderProfile {
        id: "offline".into(),
        name: "offline".into(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "fixture-model".into(),
        base_url: Some(format!("http://{}", listener.local_addr().unwrap())),
    }];
    cfg.default_profile_id = Some("offline".into());
    let _server = start(home.path(), cfg, SECRET).await;
    let result = cli(home.path(), "profiles").await;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept())
            .await
            .is_err()
    );
}
