use std::fs;

use axum::{body::to_bytes, response::IntoResponse};
use rushdino_common::{
    AppError, ProviderErrorKind, ProviderFailure, RefusalKind,
    digest::{sha256_hex, sha256_null_delimited},
    error::ApiErrorEnvelope,
    init::{WORK_DIR, ensure_rushdino_dir_at},
    server_lifetime::{home_id, lock_home},
};

#[test]
fn null_delimited_hash_prevents_boundary_collisions() {
    assert_ne!(
        sha256_null_delimited(&["ab", "c"]),
        sha256_null_delimited(&["a", "bc"])
    );
    let expected = sha256_hex(b"openai\0tok\0https://example.com\0");
    assert_eq!(
        sha256_null_delimited(&["openai", "tok", "https://example.com"]),
        expected
    );
}

#[tokio::test]
async fn error_response_includes_stable_code_and_retryable() {
    let retryable_err = AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::RateLimited,
        http_status: Some(429),
        message: "slow down".to_owned(),
    });
    assert_eq!(retryable_err.error_code(), "rate_limited");
    assert!(retryable_err.is_retryable());
    let resp = retryable_err.into_response();
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let env: ApiErrorEnvelope = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(env.code.as_deref(), Some("rate_limited"));
    assert!(env.retryable);

    let refused_err = AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "budget_exceeded",
        message: "over budget".to_owned(),
    };
    assert_eq!(refused_err.error_code(), "budget_exceeded");
    assert!(!refused_err.is_retryable());
    let resp = refused_err.into_response();
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let env: ApiErrorEnvelope = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(env.code.as_deref(), Some("budget_exceeded"));
    assert!(!env.retryable);
}

#[test]
fn lock_home_prevents_concurrent_owners_and_normalizes_home_id() {
    let dir = tempfile::tempdir().unwrap();
    let held = lock_home(dir.path()).unwrap();
    assert!(lock_home(dir.path()).is_err());
    assert_eq!(
        home_id(dir.path()).unwrap(),
        home_id(&dir.path().join(".")).unwrap()
    );
    drop(held);
    assert!(lock_home(dir.path()).is_ok());
}

#[test]
fn ensure_rushdino_dir_escapes_quoted_home_path_in_config_toml() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join(r#"a "quoted" home"#);
    ensure_rushdino_dir_at(&home).unwrap();
    let raw = fs::read_to_string(home.join("config.toml")).unwrap();
    let config: toml::Value = toml::from_str(&raw).unwrap();
    assert_eq!(config["data_dir"].as_str().unwrap(), home.to_str().unwrap());
    assert_eq!(
        config["db_path"].as_str().unwrap(),
        home.join("data.db").to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn ensure_rushdino_dir_restricts_home_permissions_regardless_of_umask() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o777)).unwrap();
    ensure_rushdino_dir_at(&home).unwrap();
    assert_eq!(
        fs::metadata(&home).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn repeated_initialization_preserves_existing_home_contents() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let paths = [
        "trials/results",
        "studios/draft",
        "projects/source",
        "plugins/custom",
        "workspaces/notes",
        ".supervisor/config",
        "upload-staging/part",
        "tmp/telegram-media/photo",
        ".workflow-dispatcher.lock",
        "data.db.workflow-dispatcher.lock",
        ".rushdino-state.json",
        ".shared-agent-definitions-v1",
        "config.toml",
        "credentials.toml",
    ];
    for rel in paths {
        let path = home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, rel).unwrap();
    }
    for _ in 0..2 {
        ensure_rushdino_dir_at(home).unwrap();
        assert!(home.join(WORK_DIR).is_dir());
        for rel in paths {
            assert_eq!(fs::read_to_string(home.join(rel)).unwrap(), rel);
        }
    }
}
