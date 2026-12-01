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
fn a_retired_hmac_off_switch_still_loads() {
    // Operator authentication is always on (ADR 0063); an upgraded config keeps loading.
    let config = load("[security]\nhmac_auth_enabled = false\nallowed_origins = []\n");
    assert!(config.security.allowed_origins.is_empty());
}

#[test]
fn permission_policy_defaults_to_standard_and_round_trips() {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join("config.toml");
    fs::write(&path, "[security]\nallowed_origins = []\n").expect("legacy config");
    let mut config = AppConfig::load_from_path(&path).expect("load legacy config");
    assert_eq!(
        serde_json::to_value(&config).unwrap()["security"]["permission_policy"],
        "standard"
    );

    for policy in ["auto_review", "full_access", "standard"] {
        let mut value = serde_json::to_value(&config).unwrap();
        value["security"]["permission_policy"] = policy.into();
        config = serde_json::from_value(value).expect("valid policy");
        config.save_to_path(&path).expect("save config");
        config = AppConfig::load_from_path(&path).expect("reload config");
        assert_eq!(
            serde_json::to_value(&config).unwrap()["security"]["permission_policy"],
            policy
        );
    }
    let mut value = serde_json::to_value(&config).unwrap();
    value["security"]["permission_policy"] = "unknown".into();
    assert!(serde_json::from_value::<AppConfig>(value).is_err());
}

#[test]
fn a_retired_web_section_still_loads_and_is_dropped_on_save() {
    // The browser workspace is gone; an upgraded config keeps loading.
    let config = load("[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = 28848\nallowed_hosts = [\"box.ts.net\"]\n");
    let saved = toml::to_string(&config).unwrap();
    assert!(!saved.contains("[web]"), "{saved}");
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
fn sandbox_is_on_unless_the_operator_saved_it_off() {
    let home = tempfile::tempdir().expect("tempdir");
    let path = home.path().join("config.toml");
    fs::write(&path, "[security]\nallowed_origins = []\n").expect("legacy config");
    let mut config = AppConfig::load_from_path(&path).expect("load legacy config");
    assert!(
        config.security.sandbox,
        "a config without the key keeps the fence"
    );
    config.security.sandbox = false;
    config.save_to_path(&path).expect("save config");
    assert!(
        !AppConfig::load_from_path(&path)
            .expect("reload")
            .security
            .sandbox
    );
}
