use std::{
    fs,
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rushdino_common::config::{
    AppConfig, AuthMethod, DEFAULT_SANDBOX_PRESETS, NewProfile, Provider, ProviderProfile,
    is_cli_profile_id, lock_config,
};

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

fn new_profile(kind: Provider, auth: AuthMethod, base_url: Option<&str>) -> NewProfile {
    NewProfile {
        name: "p".into(),
        provider_kind: kind,
        auth_method: auth,
        base_url: base_url.map(str::to_owned),
        api_key: Some("sk-key".into()),
    }
}

fn sign_in(provider_kind: Provider, base_url: Option<&str>) -> ProviderProfile {
    ProviderProfile {
        id: "acct".into(),
        name: "Account".into(),
        provider_kind,
        auth_method: AuthMethod::OAuth,
        base_url: base_url.map(str::to_owned),
    }
}

#[test]
fn retired_config_sections_and_keys_load_and_drop_on_save() {
    let config = load(concat!(
        "brave_search_endpoint = \"https://api.search.brave.com/res/v1/web/search\"\n",
        "fallback_profile_ids = [\"old\"]\n",
        "[agent]\ntool_scope = \"full\"\ntool_selection = \"jev\"\nmodel_selection = \"auto\"\nmax_iterations = 7\n",
        "[security]\nhmac_auth_enabled = false\nallowed_origins = []\npermission_policy = \"auto_review\"\nsandbox = false\ntrusted_proxies = [\"10.0.0.0/8\"]\n",
        "[web]\nenabled = true\nhost = \"127.0.0.1\"\nport = 28848\nallowed_hosts = [\"box.example.com\"]\n",
        "[spaces]\nenabled = [\"build\", \"office\"]\n",
        "[storage]\nbackend = \"s3\"\nbucket = \"old\"\n",
        "[compaction]\nthreshold = 0.8\nkeep_recent = 0.3\n",
        "[coding_agents]\nbin_dirs = [\"/opt/agents/bin\"]\n",
        "[openai]\nmodel = \"gpt-old\"\n",
        "[anthropic]\nmodel = \"claude-old\"\n",
        "[prompt]\nepoch_retention_days = 7\npending_epoch_idle_minutes = 10\npinned_instructions_max_chars = 3000\n",
        "[[mcp_servers]]\nname = \"gmail\"\nurl = \"https://gmailmcp.googleapis.com/mcp/v1\"\noauth = true\nscopes = [\"https://www.googleapis.com/auth/gmail.readonly\"]\nbots = [\"writer\"]\n",
    ));
    assert_eq!(config.agent.max_iterations, Some(7));
    let gmail = &config.mcp_servers[0];
    assert!(gmail.oauth);

    let saved = toml::to_string(&config).unwrap();
    for key in [
        "model_selection",
        "permission_policy",
        "sandbox",
        "hmac_auth_enabled",
        "[security]",
        "[web]",
        "[spaces]",
        "[storage]",
        "[compaction]",
        "[coding_agents]",
        "[prompt]",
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
fn invalid_setting_names_the_file_and_how_to_recover() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("config.toml");
    let input = "[agent]\nmax_iterations = 'invalid'\n";
    fs::write(&path, input).unwrap();
    let error = AppConfig::load_from_path(&path).unwrap_err().to_string();
    for hint in [
        "max_iterations",
        &path.display().to_string(),
        "rushdino init",
    ] {
        assert!(error.contains(hint), "{error}");
    }
    assert_eq!(fs::read_to_string(path).unwrap(), input);
}

#[test]
fn saved_profile_of_removed_provider_is_named_and_left_in_place() {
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
fn sandbox_section_loads_custom_and_partial_toml() {
    let expected: Vec<String> = DEFAULT_SANDBOX_PRESETS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();

    let custom = load(concat!(
        "[sandbox]\n",
        "presets = [\"ssh\"]\n",
        "deny_read = [\"~/taxes\"]\n",
        "deny_write = [\"/opt/prod\"]\n",
        "allow_read = [\"~/.ssh/config\"]\n",
        "allow_hosts = [\"api.example.com\"]\n",
    ));
    assert_eq!(custom.sandbox.presets, vec!["ssh"]);
    assert_eq!(custom.sandbox.deny_read, vec!["~/taxes"]);
    assert_eq!(custom.sandbox.deny_write, vec!["/opt/prod"]);
    assert_eq!(custom.sandbox.allow_read, vec!["~/.ssh/config"]);
    assert_eq!(custom.sandbox.allow_hosts, vec!["api.example.com"]);

    // Partial [sandbox] keeps default presets when `presets` is omitted.
    let partial = load("[sandbox]\nallow_hosts = [\"api.acme.dev\"]\n");
    assert_eq!(partial.sandbox.presets, expected);
    assert_eq!(partial.sandbox.allow_hosts, vec!["api.acme.dev"]);
}

#[test]
fn competing_config_writers_wait_until_lock_is_released() {
    let home = tempfile::tempdir().unwrap();
    let cfg_path = home.path().join("config.toml");
    let first = lock_config(&cfg_path).unwrap();

    let started = Arc::new(Barrier::new(2));
    let acquired = Arc::new(AtomicBool::new(false));
    let worker = {
        let cfg_path = cfg_path.clone();
        let started = Arc::clone(&started);
        let acquired = Arc::clone(&acquired);
        std::thread::spawn(move || {
            started.wait();
            let _lock = lock_config(&cfg_path).unwrap();
            acquired.store(true, Ordering::SeqCst);
        })
    };

    started.wait();
    std::thread::sleep(Duration::from_millis(25));
    assert!(
        !acquired.load(Ordering::SeqCst),
        "second writer acquired lock before first released it"
    );
    drop(first);
    worker.join().unwrap();
    assert!(acquired.load(Ordering::SeqCst));
}

#[test]
fn openai_and_anthropic_connect_only_by_sign_in() {
    for kind in [Provider::OpenAI, Provider::Anthropic] {
        for base_url in [None, Some("https://proxy.example/v1")] {
            let error = new_profile(kind.clone(), AuthMethod::ApiKey, base_url)
                .validate()
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("Sign in from Settings"),
                "{kind:?} {base_url:?}: {error}"
            );
            new_profile(kind.clone(), AuthMethod::OAuth, base_url)
                .validate()
                .unwrap();
        }
    }
    new_profile(Provider::OpenRouter, AuthMethod::ApiKey, None)
        .validate()
        .unwrap();
    let missing_key = NewProfile {
        api_key: None,
        ..new_profile(Provider::OpenRouter, AuthMethod::ApiKey, None)
    };
    assert!(
        missing_key.validate().is_err(),
        "key-only providers must require an API key"
    );
}

#[test]
fn saved_api_key_profile_loads_but_is_rejected_as_unusable() {
    let profile: ProviderProfile = toml::from_str(
        "id = \"old\"\nname = \"Old\"\nprovider_kind = \"anthropic\"\nauth_method = \"apikey\"\nbase_url = \"https://api.example\"\n",
    )
    .expect("an old API-key profile still loads");
    let error = profile.require_usable().unwrap_err().to_string();
    assert!(error.contains("Sign in from Settings"), "{error}");

    let signed_in = ProviderProfile {
        auth_method: AuthMethod::OAuth,
        ..profile
    };
    assert!(signed_in.require_usable().is_err());
    ProviderProfile {
        base_url: None,
        ..signed_in
    }
    .require_usable()
    .unwrap();
}

#[cfg(not(feature = "test-support"))]
#[test]
fn shipped_builds_never_accept_a_loopback_profile() {
    for auth_method in [AuthMethod::ApiKey, AuthMethod::OAuth] {
        let profile = ProviderProfile {
            id: "mock".into(),
            name: "Mock".into(),
            provider_kind: Provider::OpenAI,
            auth_method,
            base_url: Some("http://127.0.0.1:9/v1".into()),
        };
        assert!(!profile.is_test_mock());
        assert!(profile.require_usable().is_err());
    }
}

#[cfg(feature = "test-support")]
#[test]
fn test_mock_accepts_only_loopback_sign_in_profiles() {
    let mock = |provider_kind, auth_method, base_url: &str| ProviderProfile {
        id: "mock".into(),
        name: "Mock".into(),
        provider_kind,
        auth_method,
        base_url: Some(base_url.into()),
    };
    assert!(mock(Provider::OpenAI, AuthMethod::OAuth, "http://127.0.0.1:9/v1").is_test_mock());
    assert!(mock(Provider::Anthropic, AuthMethod::OAuth, "http://localhost:9").is_test_mock());
    assert!(
        !mock(
            Provider::OpenAI,
            AuthMethod::ApiKey,
            "http://127.0.0.1:9/v1"
        )
        .is_test_mock()
    );
    assert!(
        !mock(
            Provider::OpenAI,
            AuthMethod::OAuth,
            "https://proxy.example/v1"
        )
        .is_test_mock()
    );
    assert!(
        !mock(
            Provider::OpenRouter,
            AuthMethod::ApiKey,
            "http://127.0.0.1:9"
        )
        .is_test_mock()
    );
    for remote in [
        "http://localhost:9@evil.example/v1",
        "http://127.0.0.1:9@evil.example",
        "http://localhost.evil.example:9/v1",
    ] {
        assert!(
            !mock(Provider::OpenAI, AuthMethod::OAuth, remote).is_test_mock(),
            "{remote}"
        );
    }
}

#[test]
fn sign_in_endpoint_allows_only_official_provider_hosts() {
    for (kind, official) in [
        (Provider::Anthropic, "https://api.anthropic.com"),
        (Provider::Anthropic, "https://api.anthropic.com/"),
        (Provider::Anthropic, "https://API.anthropic.com/v1"),
        (Provider::OpenAI, "https://api.openai.com/v1"),
        (Provider::OpenAI, "https://chatgpt.com/backend-api"),
    ] {
        let profile = sign_in(kind.clone(), Some(official));
        assert_eq!(profile.sign_in_endpoint(), Ok(None), "{official}");
        assert!(profile.require_usable().is_ok(), "{official}");
    }
    for kind in [Provider::Anthropic, Provider::OpenAI] {
        assert_eq!(sign_in(kind.clone(), None).sign_in_endpoint(), Ok(None));
        assert_eq!(sign_in(kind, Some("  ")).sign_in_endpoint(), Ok(None));
    }
    for (kind, foreign) in [
        (Provider::Anthropic, "https://proxy.example/v1"),
        (Provider::Anthropic, "http://api.anthropic.com"),
        (Provider::Anthropic, "https://user:pw@api.anthropic.com"),
        (
            Provider::Anthropic,
            "https://api.anthropic.com@evil.example",
        ),
        (Provider::Anthropic, "https://api.anthropic.com.evil"),
        (Provider::Anthropic, "https://api.anthropic.com:8443"),
        (Provider::Anthropic, "https://chatgpt.com"),
        (Provider::Anthropic, "not a url"),
        (Provider::OpenAI, "https://proxy.example/backend-api"),
        (Provider::OpenAI, "http://chatgpt.com/backend-api"),
        (Provider::OpenAI, "https://chatgpt.com.evil/backend-api"),
        (Provider::OpenAI, "https://api.anthropic.com"),
    ] {
        let profile = sign_in(kind, Some(foreign));
        profile.sign_in_endpoint().expect_err(foreign);
        assert!(profile.require_usable().is_err(), "{foreign}");
    }
}

#[test]
fn antigravity_and_cli_profiles_are_virtual_only() {
    assert!(is_cli_profile_id("cli:claude"));
    assert!(!is_cli_profile_id("profile-123"));

    assert!(
        Provider::Antigravity
            .check_connection(&AuthMethod::Cli)
            .is_ok()
    );
    assert!(
        Provider::Antigravity
            .check_connection(&AuthMethod::ApiKey)
            .is_err()
    );
    assert!(Provider::OpenAI.check_connection(&AuthMethod::Cli).is_ok());
    assert!(
        Provider::Anthropic
            .check_connection(&AuthMethod::Cli)
            .is_ok()
    );
    assert!(
        Provider::OpenCode
            .check_connection(&AuthMethod::Cli)
            .is_ok()
    );
    assert!(
        Provider::OpenRouter
            .check_connection(&AuthMethod::Cli)
            .is_err()
    );

    let manual_cli = new_profile(Provider::Anthropic, AuthMethod::Cli, None);
    assert!(manual_cli.validate().is_err());
    let manual_agy = new_profile(Provider::Antigravity, AuthMethod::Cli, None);
    assert!(manual_agy.validate().is_err());

    let cli_profile = ProviderProfile {
        id: "cli:antigravity".into(),
        name: "Antigravity".into(),
        provider_kind: Provider::Antigravity,
        auth_method: AuthMethod::Cli,
        base_url: None,
    };
    assert!(cli_profile.require_usable().is_ok());
}
