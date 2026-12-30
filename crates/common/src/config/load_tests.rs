use super::*;

#[test]
fn retired_config_sections_and_keys_load_and_drop_on_save() {
    // Retired sections and switches are ignored on load and omitted on save while active settings survive.
    let config = load(
        concat!(
            "brave_search_endpoint = \"https://api.search.brave.com/res/v1/web/search\"\n",
            "fallback_profile_ids = [\"old\"]\n",
            "[agent]\ntool_scope = \"full\"\ntool_selection = \"jev\"\nmodel_selection = \"auto\"\nmax_iterations = 7\n",
            "[security]\nhmac_auth_enabled = false\nallowed_origins = []\npermission_policy = \"auto_review\"\nsandbox = false\ntrusted_proxies = [\"10.0.0.0/8\"]\n",
            "[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = 28848\nallowed_hosts = [\"box.example.com\"]\n",
            "[spaces]\nenabled = [\"build\", \"office\"]\n",
            "[openai]\nmodel = \"gpt-old\"\n",
            "[anthropic]\nmodel = \"claude-old\"\n",
            "[prompt]\nepoch_retention_days = 7\npending_epoch_idle_minutes = 10\npinned_instructions_max_chars = 3000\n",
            "[[mcp_servers]]\nname = \"gmail\"\nurl = \"https://gmailmcp.googleapis.com/mcp/v1\"\noauth = true\nscopes = [\"https://www.googleapis.com/auth/gmail.readonly\"]\nbots = [\"writer\"]\n",
        ),
    );
    assert_eq!(config.agent.max_iterations, Some(7));
    assert_eq!(config.security.trusted_proxies, vec!["10.0.0.0/8"]);
    assert_eq!(
        config.tinyfish_search_endpoint,
        "https://api.search.tinyfish.ai"
    );
    assert_eq!(config.prompt.pinned_instructions_max_chars, 3000);
    let gmail = &config.mcp_servers[0];
    assert!(gmail.oauth);

    let saved = toml::to_string(&config).unwrap();
    for key in [
        "model_selection",
        "permission_policy",
        "sandbox",
        "hmac_auth_enabled",
        "[web]",
        "[spaces]",
        "brave_search_endpoint",
        "fallback_profile_ids",
        "[openai]",
        "[anthropic]",
        "epoch_retention_days",
        "pending_epoch_idle_minutes",
        "bots",
    ] {
        assert!(!saved.contains(key), "{key} remained in:\n{saved}");
    }
    let reloaded = load(&saved);
    assert!(gmail.same_connection(&reloaded.mcp_servers[0]));
}

#[test]
fn retired_coding_agent_keys_still_load() {
    let config = load("[coding_agents]\nbin_dirs = [\"/opt/agents/bin\"]\nhome = \"/Users/op\"\n");
    assert_eq!(
        config.local_clis.bin_dirs,
        [std::path::PathBuf::from("/opt/agents/bin")]
    );
    assert_eq!(
        config.local_clis.home.as_deref(),
        Some(std::path::Path::new("/Users/op"))
    );
}

const PROFILE: &str = "[[profiles]]\nid = \"router\"\nname = \"Router\"\nprovider_kind = \"openrouter\"\nauth_method = \"apikey\"\ndefault_model = \"openrouter/auto\"\n";

fn load(toml: &str) -> AppConfig {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("config.toml");
    fs::write(&path, toml).expect("write config");
    AppConfig::load_from_path(&path).expect("load config")
}

fn choice(config: &AppConfig) -> Option<(&str, &str)> {
    config
        .chat_model_choice
        .as_ref()
        .map(|choice| (choice.profile_id.as_str(), choice.model.as_str()))
}

#[test]
fn chat_model_choice_legacy_migration_and_save() {
    let followed = load(&format!(
        "{PROFILE}\n[chat_model_choice]\nprofile_id = \"router\"\n"
    ));
    assert_eq!(choice(&followed), Some(("router", "openrouter/auto")));

    let explicit = load(&format!(
        "{PROFILE}\n[chat_model_choice]\nprofile_id = \"router\"\nmodel = \"x/y:free\"\n"
    ));
    assert_eq!(choice(&explicit), Some(("router", "x/y:free")));

    let orphan = load("[chat_model_choice]\nprofile_id = \"gone\"\n");
    assert_eq!(choice(&orphan), None);

    let never_chose = load(PROFILE);
    assert_eq!(choice(&never_chose), Some(("router", "openrouter/auto")));

    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("config.toml");
    fs::write(&path, PROFILE).expect("write config");
    AppConfig::load_from_path(&path)
        .expect("load config")
        .save_to_path(&path)
        .expect("save config");
    let saved = fs::read_to_string(&path).expect("read config");
    assert!(!saved.contains("default_model"), "{saved}");
    assert_eq!(
        choice(&AppConfig::load_from_path(&path).expect("reload")),
        Some(("router", "openrouter/auto"))
    );
}

#[test]
fn storage_config_defaults_to_local_and_round_trips_s3() {
    let default_cfg = load("");
    assert_eq!(
        default_cfg.storage.backend,
        super::super::StorageBackend::Local
    );
    assert_eq!(default_cfg.storage.region, "auto");
    assert_eq!(default_cfg.storage.prefix, "media");
    assert_eq!(default_cfg.storage.bucket, None);
    assert_eq!(default_cfg.storage.endpoint, None);
    assert_eq!(default_cfg.storage.path_style, None);

    let s3_cfg = load(
        "[storage]\nbackend = \"s3\"\nbucket = \"rushdino-media\"\nendpoint = \"https://r2.example.com\"\nregion = \"us-east-1\"\nprefix = \"uploads-prod\"\npath_style = true\n",
    );
    assert_eq!(s3_cfg.storage.backend, super::super::StorageBackend::S3);
    assert_eq!(s3_cfg.storage.bucket.as_deref(), Some("rushdino-media"));
    assert_eq!(
        s3_cfg.storage.endpoint.as_deref(),
        Some("https://r2.example.com")
    );
    assert_eq!(s3_cfg.storage.region, "us-east-1");
    assert_eq!(s3_cfg.storage.prefix, "uploads-prod");
    assert_eq!(s3_cfg.storage.path_style, Some(true));

    let serialized = toml::to_string(&s3_cfg).expect("serialize storage config");
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("config.toml");
    fs::write(&path, serialized).expect("write serialized config");
    let reloaded = AppConfig::load_from_path(&path).expect("reload config");
    assert_eq!(reloaded.storage, s3_cfg.storage);
}

#[test]
fn invalid_setting_names_the_file_and_how_to_recover() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("config.toml");
    let input = "[agent]\nmax_iterations = 'invalid'\n";
    std::fs::write(&path, input).unwrap();
    let error = AppConfig::load_from_path(&path).unwrap_err().to_string();
    for hint in [
        "max_iterations",
        &path.display().to_string(),
        "rushdino init",
    ] {
        assert!(error.contains(hint), "{error}");
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), input);
}

#[test]
fn a_saved_profile_of_a_removed_provider_is_named_and_left_in_place() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("config.toml");
    fs::write(
        &path,
        format!("{PROFILE}\n[[profiles]]\nid = \"local-7\"\nname = \"Local\"\nprovider_kind = \"retired-kind\"\nauth_method = \"none\"\n"),
    )
    .expect("write config");
    let error = AppConfig::load_from_path(&path)
        .expect_err("a removed provider kind must not load")
        .to_string();
    assert!(
        error.contains("\"local-7\"")
            && error.contains("\"retired-kind\"")
            && error.contains("no longer supported"),
        "{error}"
    );
    assert!(error.contains(&path.display().to_string()), "{error}");
    assert!(
        fs::read_to_string(&path).unwrap().contains("local-7"),
        "the config was rewritten"
    );
}
