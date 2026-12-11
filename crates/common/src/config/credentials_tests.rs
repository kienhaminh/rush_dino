use super::*;

#[test]
fn a_kept_secret_is_never_replaced() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");
    fs::write(&path, "api_secret = \"kept\"\ntinyfish_api_key = \"b\"\n").expect("write");

    assert_eq!(
        CredentialsConfig::ensure_api_secret_at(&path).unwrap(),
        "kept"
    );
    let reloaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(reloaded.api_secret.as_deref(), Some("kept"));
    assert_eq!(reloaded.tinyfish_api_key.as_deref(), Some("b"));
}

#[test]
fn a_missing_or_blank_secret_becomes_a_random_owner_only_one() {
    let home = tempfile::tempdir().expect("home");
    let mut secrets = Vec::new();
    for (name, source) in [
        ("blank", "api_secret = \"  \"\n"),
        ("missing", "tinyfish_api_key = \"b\"\n"),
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
        "openai_api_key = \"sk-old\"\nanthropic_api_key = \"sk-ant-old\"\nbrave_api_key = \"sk-brave-old\"\ntinyfish_api_key = \"b\"\n",
    )
    .expect("write");

    let loaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(loaded.tinyfish_api_key.as_deref(), Some("b"));
    loaded.save_to_path(&path).unwrap();

    let saved = fs::read_to_string(&path).unwrap();
    assert!(
        !saved.contains("sk-old")
            && !saved.contains("sk-ant-old")
            && !saved.contains("sk-brave-old"),
        "retired keys are dropped on save: {saved}"
    );
    assert_eq!(
        CredentialsConfig::load_from_path(&path)
            .unwrap()
            .tinyfish_api_key
            .as_deref(),
        Some("b")
    );
}

#[test]
fn secret_values_and_masked_json_cover_every_secret_and_keep_expiry() {
    let mut creds = CredentialsConfig {
        tinyfish_api_key: Some("  tinyfish-key  ".into()),
        typesafe_api_key: Some("ts-key".into()),
        gemini_api_key: Some("gem-key".into()),
        openai_decisions_api_key: Some("decisions-key".into()),
        api_secret: Some("hex-secret".into()),
        ..Default::default()
    };
    creds
        .telegram_bot_tokens
        .insert("main".into(), "bot-tok-1".into());
    creds
        .telegram_bot_tokens
        .insert("blank".into(), "   ".into());
    creds.profiles.insert(
        "p1".into(),
        ProfileSecrets {
            api_key: Some("p-api".into()),
            access_token: Some("p-acc".into()),
            refresh_token: Some("p-ref".into()),
            token_expires_at: Some(1_700_000_000),
        },
    );

    let secrets = creds.secret_values();
    for expected in [
        "tinyfish-key",
        "ts-key",
        "gem-key",
        "decisions-key",
        "hex-secret",
        "bot-tok-1",
        "p-api",
        "p-acc",
        "p-ref",
    ] {
        assert!(secrets.contains(&expected.to_owned()), "missing {expected}");
    }
    assert_eq!(secrets.len(), 9);

    let masked = creds.masked_json();
    assert_eq!(masked["tinyfish_api_key"], REDACTED_SECRET);
    assert_eq!(masked["typesafe_api_key"], REDACTED_SECRET);
    assert_eq!(masked["gemini_api_key"], REDACTED_SECRET);
    assert_eq!(masked["openai_decisions_api_key"], REDACTED_SECRET);
    assert_eq!(masked["api_secret"], REDACTED_SECRET);
    assert_eq!(masked["telegram_bot_tokens"]["main"], REDACTED_SECRET);
    assert_eq!(masked["profiles"]["p1"]["api_key"], REDACTED_SECRET);
    assert_eq!(masked["profiles"]["p1"]["access_token"], REDACTED_SECRET);
    assert_eq!(masked["profiles"]["p1"]["refresh_token"], REDACTED_SECRET);
    assert_eq!(masked["profiles"]["p1"]["token_expires_at"], 1_700_000_000);
}

#[test]
fn decisions_key_persists_and_environment_fallback_respects_gateway() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("credentials.toml");
    let creds = CredentialsConfig {
        openai_decisions_api_key: Some("saved".into()),
        ..Default::default()
    };
    creds.save_to_path(&path).unwrap();
    assert_eq!(
        CredentialsConfig::load_from_path(&path)
            .unwrap()
            .openai_decisions_api_key
            .as_deref(),
        Some("saved")
    );
    for (dedicated, openai, base, expected) in [
        (
            Some("dedicated"),
            Some("gateway"),
            Some("https://gateway.example/v1"),
            Some("dedicated"),
        ),
        (None, Some("official"), None, Some("official")),
        (
            None,
            Some("official"),
            Some("https://api.openai.com/v1/"),
            Some("official"),
        ),
        (
            None,
            Some("gateway"),
            Some("https://gateway.example/v1"),
            None,
        ),
        (
            None,
            Some("gateway"),
            Some("https://api.openai.com.evil/v1"),
            None,
        ),
        (Some("  "), Some("official"), None, Some("official")),
    ] {
        assert_eq!(
            decisions_env_key(
                dedicated.map(str::to_owned),
                openai.map(str::to_owned),
                base.map(str::to_owned)
            )
            .as_deref(),
            expected
        );
    }
}

#[test]
fn connector_sign_ins_are_secret_but_keep_what_is_not() {
    let mut creds = CredentialsConfig::default();
    creds.mcp_oauth_clients.insert(
        "https://accounts.google.com".into(),
        McpOAuthClient {
            client_id: "client.apps.example".into(),
            client_secret: Some("client-secret".into()),
        },
    );
    creds.mcp_oauth.insert(
        "gmail".into(),
        McpOAuthGrant {
            url: "https://gmailmcp.googleapis.com/mcp/v1".into(),
            issuer: "https://accounts.google.com".into(),
            client_id: "client.apps.example".into(),
            client_secret: Some("client-secret".into()),
            access_token: "grant-access".into(),
            refresh_token: Some("grant-refresh".into()),
            expires_at: Some(1_800_000_000),
            ..Default::default()
        },
    );

    let secrets = creds.secret_values();
    for expected in ["client-secret", "grant-access", "grant-refresh"] {
        assert!(secrets.contains(&expected.to_owned()), "missing {expected}");
    }
    let masked = creds.masked_json();
    let client = &masked["mcp_oauth_clients"]["https://accounts.google.com"];
    assert_eq!(client["client_secret"], REDACTED_SECRET);
    assert_eq!(client["client_id"], "client.apps.example");
    let grant = &masked["mcp_oauth"]["gmail"];
    for field in ["access_token", "refresh_token", "client_secret"] {
        assert_eq!(grant[field], REDACTED_SECRET, "{field}");
    }
    assert_eq!(grant["expires_at"], 1_800_000_000);
    assert_eq!(grant["issuer"], "https://accounts.google.com");

    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");
    creds.save_to_path(&path).unwrap();
    let reloaded = CredentialsConfig::load_from_path(&path).unwrap();
    assert_eq!(reloaded.mcp_oauth, creds.mcp_oauth);
    assert_eq!(reloaded.mcp_oauth_clients, creds.mcp_oauth_clients);
}

#[test]
fn save_to_path_uses_unique_temp_files_without_leaving_fixed_credentials_tmp() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("credentials.toml");
    let creds = CredentialsConfig {
        api_secret: Some("secret-1".into()),
        ..Default::default()
    };
    creds.save_to_path(&path).unwrap();
    assert!(!home.path().join("credentials.tmp").exists());
    assert_eq!(
        CredentialsConfig::load_from_path(&path)
            .unwrap()
            .api_secret(),
        Some("secret-1")
    );
}
