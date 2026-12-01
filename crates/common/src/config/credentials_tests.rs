use super::*;

#[test]
fn a_kept_secret_is_never_replaced() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");
    fs::write(&path, "api_secret = \"kept\"\nbrave_api_key = \"b\"\n").expect("write");

    assert_eq!(
        CredentialsConfig::ensure_api_secret_at(&path).unwrap(),
        "kept"
    );
    let reloaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(reloaded.api_secret.as_deref(), Some("kept"));
    assert_eq!(reloaded.brave_api_key.as_deref(), Some("b"));
}

#[test]
fn a_missing_or_blank_secret_becomes_a_random_owner_only_one() {
    let home = tempfile::tempdir().expect("home");
    let mut secrets = Vec::new();
    for (name, source) in [
        ("blank", "api_secret = \"  \"\n"),
        ("missing", "brave_api_key = \"b\"\n"),
    ] {
        let path = home.path().join(format!("{name}.toml"));
        fs::write(&path, source).expect("write");

        let secret = CredentialsConfig::ensure_api_secret_at(&path).unwrap();

        assert_eq!(secret.len(), 64, "{name}: a hex 256-bit key");
        assert!(secret.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
        assert_eq!(
            CredentialsConfig::load_from_path(&path)
                .unwrap()
                .api_secret(),
            Some(secret.as_str()),
            "{name}: written to the file"
        );
        assert_eq!(
            CredentialsConfig::ensure_api_secret_at(&path).unwrap(),
            secret,
            "{name}: stable once written"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name}: owner-only");
        }
        secrets.push(secret);
    }
    assert_ne!(secrets[0], secrets[1], "each home gets its own secret");
}

#[test]
fn a_home_without_a_credentials_file_gets_one() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");

    let secret = CredentialsConfig::ensure_api_secret_at(&path).unwrap();

    assert_eq!(
        CredentialsConfig::load_from_path(&path)
            .unwrap()
            .api_secret(),
        Some(secret.as_str())
    );
}

#[test]
fn the_v0_1_3_telegram_token_becomes_mains_and_survives_a_save() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");
    fs::write(&path, "telegram_bot_token = \" 123:abc \"\n").expect("write");

    let loaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(
        loaded.telegram_bot_tokens.get("main").map(String::as_str),
        Some("123:abc")
    );
    loaded.save_to_path(&path).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("telegram_bot_token ="), "{saved}");
    let reloaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(
        reloaded.telegram_bot_tokens.get("main").map(String::as_str),
        Some("123:abc")
    );

    fs::write(
        &path,
        "telegram_bot_token = \"old\"\n[telegram_bot_tokens]\nmain = \"new\"\n",
    )
    .expect("write");
    let current = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(
        current.telegram_bot_tokens.get("main").map(String::as_str),
        Some("new")
    );
}

// Failure cases: a file from before OpenAI and Anthropic keys were retired fails to load, or
// its retired keys survive a save.
#[test]
fn a_file_with_old_openai_and_anthropic_keys_still_loads_and_saves() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");
    fs::write(
        &path,
        "openai_api_key = \"sk-old\"\nanthropic_api_key = \"sk-ant-old\"\nbrave_api_key = \"b\"\n",
    )
    .expect("write");

    let loaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(loaded.brave_api_key.as_deref(), Some("b"));
    loaded.save_to_path(&path).unwrap();

    let saved = fs::read_to_string(&path).unwrap();
    assert!(
        !saved.contains("sk-old") && !saved.contains("sk-ant-old"),
        "retired keys are dropped on save: {saved}"
    );
    assert_eq!(
        CredentialsConfig::load_from_path(&path)
            .unwrap()
            .brave_api_key
            .as_deref(),
        Some("b")
    );
}
