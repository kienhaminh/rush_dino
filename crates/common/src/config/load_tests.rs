use super::*;

#[test]
fn retired_agent_tool_keys_still_load() {
    for selection in ["auto", "manual", "codex"] {
        let config = load(&format!(
            "[agent]\ntool_scope = \"full\"\ntool_selection = \"jev\"\nmodel_selection = \"{selection}\"\nmax_iterations = 7\n"
        ));
        assert_eq!(config.agent.max_iterations, Some(7));
        let saved = toml::to_string(&config).unwrap();
        assert!(!saved.contains("model_selection"), "{saved}");
    }
}

#[test]
fn retired_security_switches_still_load_and_are_dropped_on_save() {
    // Operator authentication is always on and permission_policy/sandbox are retired; upgraded configs keep loading.
    let config = load(
        "[security]\nhmac_auth_enabled = false\nallowed_origins = []\npermission_policy = \"auto_review\"\nsandbox = false\ntrusted_proxies = [\"10.0.0.0/8\"]\n",
    );
    assert_eq!(config.security.trusted_proxies, vec!["10.0.0.0/8"]);
    let saved = toml::to_string(&config).unwrap();
    assert!(!saved.contains("permission_policy"), "{saved}");
    assert!(!saved.contains("sandbox"), "{saved}");
    assert!(!saved.contains("hmac_auth_enabled"), "{saved}");
}

#[test]
fn a_retired_web_section_still_loads_and_is_dropped_on_save() {
    // The browser workspace is gone; an upgraded config keeps loading.
    let config = load("[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = 28848\nallowed_hosts = [\"box.example.com\"]\n");
    let saved = toml::to_string(&config).unwrap();
    assert!(!saved.contains("[web]"), "{saved}");
}

#[test]
fn a_retired_spaces_section_still_loads_and_is_dropped_on_save() {
    // Space packages and their on/off switch are gone; Spaces are folders now.
    let config = load("[spaces]\nenabled = [\"build\", \"office\"]\n");
    let saved = toml::to_string(&config).unwrap();
    assert!(!saved.contains("[spaces]"), "{saved}");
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
fn a_chat_choice_that_followed_the_profile_default_keeps_that_model() {
    let config = load(&format!(
        "{PROFILE}\n[chat_model_choice]\nprofile_id = \"router\"\n"
    ));
    assert_eq!(choice(&config), Some(("router", "openrouter/auto")));
}

#[test]
fn a_chat_choice_with_its_own_model_keeps_it() {
    let config = load(&format!(
        "{PROFILE}\n[chat_model_choice]\nprofile_id = \"router\"\nmodel = \"x/y:free\"\n"
    ));
    assert_eq!(choice(&config), Some(("router", "x/y:free")));
}

#[test]
fn a_chat_choice_with_no_model_to_follow_is_dropped() {
    let config = load("[chat_model_choice]\nprofile_id = \"gone\"\n");
    assert_eq!(choice(&config), None);
}

#[test]
fn a_config_that_never_chose_keeps_chatting_with_the_first_profile_default() {
    let config = load(PROFILE);
    assert_eq!(choice(&config), Some(("router", "openrouter/auto")));
}

#[test]
fn a_saved_config_has_no_profile_default_model() {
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

#[test]
fn retired_brave_search_endpoint_still_loads_and_is_dropped_on_save() {
    let config =
        load("brave_search_endpoint = \"https://api.search.brave.com/res/v1/web/search\"\n");
    assert_eq!(
        config.tinyfish_search_endpoint,
        "https://api.search.tinyfish.ai"
    );
    let saved = toml::to_string(&config).unwrap();
    assert!(!saved.contains("brave_search_endpoint"), "{saved}");
}

#[test]
fn legacy_mcp_bot_assignments_are_ignored_and_dropped_on_save() {
    let config = load(
        "[[mcp_servers]]\nname = \"gmail\"\nurl = \"https://gmailmcp.googleapis.com/mcp/v1\"\noauth = true\nscopes = [\"https://www.googleapis.com/auth/gmail.readonly\"]\nbots = [\"writer\"]\n",
    );
    let gmail = &config.mcp_servers[0];
    assert!(gmail.oauth);
    let saved = toml::to_string(&config).unwrap();
    assert!(!saved.contains("bots"), "{saved}");
    let reloaded = load(&saved);
    assert!(gmail.same_connection(&reloaded.mcp_servers[0]));
}

#[test]
fn retired_model_fallback_and_epoch_keys_still_load_and_are_dropped_on_save() {
    let config = load(
        "fallback_profile_ids = [\"old\"]\n[openai]\nmodel = \"gpt-old\"\n[anthropic]\nmodel = \"claude-old\"\n[prompt]\nepoch_retention_days = 7\npending_epoch_idle_minutes = 10\npinned_instructions_max_chars = 3000\n",
    );
    assert_eq!(config.prompt.pinned_instructions_max_chars, 3000);
    let saved = toml::to_string(&config).unwrap();
    for key in [
        "fallback_profile_ids",
        "[openai]",
        "[anthropic]",
        "epoch_retention_days",
        "pending_epoch_idle_minutes",
    ] {
        assert!(!saved.contains(key), "{key} remained in:\n{saved}");
    }
}
