#![allow(dead_code)]
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use rushdino_common::{AppConfig, CredentialsConfig};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tower::ServiceExt;
pub const SECRET: &str = "work-fixture-credential-not-real";
pub fn config(home: &Path) -> AppConfig {
    let repo = home.join("repository");
    for args in [
        vec!["init", "--quiet", "-b", "dev"],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "base",
        ],
    ] {
        std::fs::create_dir_all(&repo).unwrap();
        assert!(std::process::Command::new("git")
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
    }
    let mut c = AppConfig::default();
    c.data_dir = home.to_path_buf();
    c.db_path = home.join("data.db");
    c.security.hmac_auth_enabled = true;
    c.gateway.telegram.enabled = false;
    c.orchestration=serde_json::from_value(json!({"pilot":{
      "version":1,"enabled":true,"exclusive":true,"test_mode":true,
      "workspaces":[{"id":"fixture","root":repo.canonicalize().unwrap(),"allowed_base_refs":["dev"],"editable_paths":["src"],"tests":[{"id":"unit","argv":["never-launch"],"cwd":".","allowed_env_names":[]}],"scope_id":"local","budget_id":"small","connection_profile_ids":["fake"]}],
      "scopes":[{"id":"local","allowed_operations":["read","edit","test"],"allowed_tools":["shell"],"network_policy":{"mode":"denied"}}],
      "budgets":[{"id":"small","max_attempts":4,"max_tokens":1000,"max_wall_time_seconds":600,"max_planning_attempts":2,"max_active_processes":1,"max_plan_nodes":16,"max_output_bytes":1000000,"max_artifact_bytes":10000000}],
      "connection_profiles":[{"kind":"fake","id":"fake"}]
    }})).unwrap();
    c
}
pub fn envelope() -> Value {
    json!({"schemaVersion":1,"commandId":uuid::Uuid::new_v4().to_string(),"workId":format!("work_{}",uuid::Uuid::new_v4()),"expectedWorkVersion":0,"expectedRevisionId":null,"request":"Fix the failing test","objective":"Tests pass","criteria":["regression covered"],"workspaceProfileId":"fixture","baseRef":"dev","scopeProfileId":"local","budgetProfileId":"small"})
}
pub fn auth(method: &str, path: &str, bytes: &[u8], secret: &str) -> String {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        secret.as_bytes(),
        &canonical_message(time, &nonce, method, path.split('?').next().unwrap(), bytes),
    );
    format!("HMAC-SHA256 {time}.{nonce}.{signature}")
}
pub async fn raw(
    app: axum::Router,
    method: &str,
    path: &str,
    bytes: Vec<u8>,
    secret: &str,
) -> (StatusCode, Value) {
    let r = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .header("authorization", auth(method, path, &bytes, secret))
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(json!({"raw":String::from_utf8_lossy(&bytes)})),
    )
}
pub async fn request(
    app: axum::Router,
    method: &str,
    path: &str,
    value: Value,
) -> (StatusCode, Value) {
    raw(
        app,
        method,
        path,
        if value.is_null() {
            vec![]
        } else {
            serde_json::to_vec(&value).unwrap()
        },
        SECRET,
    )
    .await
}
pub fn credentials(secret: &str) -> CredentialsConfig {
    CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
}
