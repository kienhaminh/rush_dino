use std::fs;

use crate::{
    config::{AppConfig, CredentialsConfig},
    init,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Serializes tests that change process env vars; tests run in parallel threads.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `f` with each `(var, value)` set, restoring the original values (or
/// removing the variables) even if `f` panics.
fn with_env_vars<F: FnOnce() + std::panic::UnwindSafe>(vars: &[(&str, &str)], f: F) {
    let _guard = ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous: Vec<_> = vars
        .iter()
        .map(|(var, _)| (*var, std::env::var(var).ok()))
        .collect();
    for (var, value) in vars {
        // SAFETY: ENV_LOCK keeps other env-changing tests out; values are restored below.
        unsafe { std::env::set_var(var, value) };
    }
    let result = std::panic::catch_unwind(f);
    for (var, value) in previous {
        match value {
            Some(v) => unsafe { std::env::set_var(var, v) },
            None => unsafe { std::env::remove_var(var) },
        }
    }
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

#[test]
fn load_default_config_without_file() {
    let root = std::env::temp_dir().join(format!("rushdino-test-{}", uuid::Uuid::new_v4()));
    let path = root.join("config.toml");
    let config = AppConfig::load_from_path(&path).expect("default config should load");
    assert_eq!(config.port, 28847);
    assert_eq!(config.host, "0.0.0.0");
    assert!(config.execution.shell_exec_sandbox.enabled);
    assert!(config
        .execution
        .shell_exec_sandbox
        .workspace_root
        .ends_with("workspaces"));
}

#[test]
fn ensure_dir_creates_expected_structure() {
    let root = std::env::temp_dir().join(format!("rushdino-test-{}", uuid::Uuid::new_v4()));
    init::ensure_rushdino_dir_at(&root).expect("dir init should work");

    assert!(root.join("documents").exists());
    assert!(root.join("plugins").exists());
    assert!(root.join("logs").exists());
    assert!(root.join("workspaces").exists());
    assert!(root.join("skills").exists());
    assert!(root.join("MEMORY.md").exists());
    assert!(root.join("agents").exists());

    let _ = fs::remove_dir_all(root);
}

#[test]
fn credentials_save_round_trip_special_chars() {
    let root = std::env::temp_dir().join(format!("rushdino-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("temp dir should be created");
    let path = root.join("credentials.toml");

    let credentials = CredentialsConfig {
        openai_api_key: Some("sk-test-\"quote\"".to_owned()),
        anthropic_api_key: Some("anthropic-line\\nvalue".to_owned()),
        brave_api_key: None,
        typesafe_api_key: None,
        gemini_api_key: None,
        profiles: std::collections::HashMap::new(),
        api_secret: None,
        telegram_bot_token: None,
    };

    credentials
        .save_to_path(&path)
        .expect("credentials should save");

    let loaded = CredentialsConfig::load_from_path(&path).expect("credentials should load");
    assert_eq!(loaded.openai_api_key, credentials.openai_api_key);
    assert_eq!(loaded.anthropic_api_key, credentials.anthropic_api_key);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn credentials_save_overwrites_existing_file() {
    let root = std::env::temp_dir().join(format!("rushdino-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("temp dir should be created");
    let path = root.join("credentials.toml");

    fs::write(&path, "openai_api_key = \"old\"\n").expect("seed credentials file");

    let credentials = CredentialsConfig {
        openai_api_key: Some("new-key".to_owned()),
        ..CredentialsConfig::default()
    };

    credentials
        .save_to_path(&path)
        .expect("credentials should save");
    let loaded = CredentialsConfig::load_from_path(&path).expect("credentials should load");

    assert_eq!(loaded.openai_api_key.as_deref(), Some("new-key"));

    let _ = fs::remove_dir_all(root);
}

#[test]
fn config_and_credentials_load_with_retired_sections() {
    let root = std::env::temp_dir().join(format!("rushdino-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("temp dir should be created");
    let path = root.join("config.toml");
    fs::write(
        &path,
        r#"
host = "127.0.0.1"
port = 28847
log_level = "info"
active_provider = "ollama"
profiles = []
fallback_profile_ids = []
data_dir = "data"
db_path = "data.db"
brave_search_endpoint = "https://api.search.brave.com/res/v1/web/search"
allowed_chat_ids = []

[ollama]
base_url = "http://localhost:11434"
model = "llama3"

[openai]
model = "gpt-4.1"

[anthropic]
model = "claude-3-5-sonnet-latest"

[gateway.telegram]
enabled = true

[gateway.discord]
enabled = false

[gateway.slack]
enabled = false

[gateway.webchat]
enabled = true

[orchestration.pilot]
version = 1
enabled = true
exclusive = true
"#,
    )
    .expect("seed config");

    let config = AppConfig::load_from_path(&path).expect("config should load");
    assert_eq!(config.port, 28847);

    let credentials_path = root.join("credentials.toml");
    fs::write(
        &credentials_path,
        "openai_api_key = \"sk-kept\"\ntelegram_bot_token = \"123:abc\"\nslack_app_token = \"xapp\"\n",
    )
    .expect("seed credentials");
    let credentials =
        CredentialsConfig::load_from_path(&credentials_path).expect("credentials should load");
    assert_eq!(credentials.openai_api_key.as_deref(), Some("sk-kept"));

    let _ = fs::remove_dir_all(root);
}

// ---------------------------------------------------------------------------
// CredentialsConfig::with_env_fallbacks
// ---------------------------------------------------------------------------

#[test]
fn env_fallback_contracts() {
    for (name, value, field) in [
        ("BRAVE_API_KEY", "brave-env-key", "brave"),
        ("OPENAI_API_KEY", "sk-env-openai", "openai"),
    ] {
        with_env_vars(&[(name, value)], || {
            let creds = CredentialsConfig::default().with_env_fallbacks();
            let actual = match field {
                "brave" => creds.brave_api_key.as_deref(),
                "openai" => creds.openai_api_key.as_deref(),
                _ => unreachable!(),
            };
            assert_eq!(actual, Some(value), "fallback for {name}");
        });
    }

    with_env_vars(
        &[
            ("ANTHROPIC_API_KEY", "anth-env"),
            ("GEMINI_API_KEY", "gemini-env"),
        ],
        || {
            let creds = CredentialsConfig::default().with_env_fallbacks();
            assert_eq!(creds.anthropic_api_key.as_deref(), Some("anth-env"));
            assert_eq!(creds.gemini_api_key.as_deref(), Some("gemini-env"));
        },
    );

    // A key that is already set in the file must not be replaced by an env var.
    with_env_vars(&[("BRAVE_API_KEY", "env-override-attempt")], || {
        let creds = CredentialsConfig {
            brave_api_key: Some("from-file".to_owned()),
            ..CredentialsConfig::default()
        }
        .with_env_fallbacks();
        assert_eq!(
            creds.brave_api_key.as_deref(),
            Some("from-file"),
            "file value must win over env var"
        );
    });

    with_env_vars(&[("BRAVE_API_KEY", "")], || {
        let creds = CredentialsConfig::default().with_env_fallbacks();
        assert!(
            creds.brave_api_key.is_none(),
            "empty env var must not populate the field"
        );
    });
}

#[test]
fn env_fallback_round_trip_with_credentials_file() {
    // Simulate the full load -> with_env_fallbacks flow: file has openai key,
    // env var provides the brave key that is missing from the file.
    let root = std::env::temp_dir().join(format!("rushdino-test-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).expect("temp dir should be created");
    let path = root.join("credentials.toml");
    fs::write(&path, "openai_api_key = \"sk-from-file\"\n").expect("write credentials");

    with_env_vars(&[("BRAVE_API_KEY", "brave-from-env")], || {
        let creds = CredentialsConfig::load_from_path(&path)
            .expect("load should succeed")
            .with_env_fallbacks();
        assert_eq!(creds.openai_api_key.as_deref(), Some("sk-from-file"));
        assert_eq!(creds.brave_api_key.as_deref(), Some("brave-from-env"));
    });

    let _ = fs::remove_dir_all(root);
}
