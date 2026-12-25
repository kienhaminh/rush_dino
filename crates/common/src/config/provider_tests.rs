use super::*;

fn new_profile(kind: Provider, auth: AuthMethod, base_url: Option<&str>) -> NewProfile {
    NewProfile {
        name: "p".into(),
        provider_kind: kind,
        auth_method: auth,
        base_url: base_url.map(str::to_owned),
        api_key: Some("sk-key".into()),
    }
}

// Failure cases: an OpenAI or Anthropic API key admitted, the refusal not pointing at sign-in,
// a sign-in profile with a base URL refused, a key-based kind refused.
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
fn a_saved_api_key_profile_loads_but_is_unusable() {
    let profile: ProviderProfile = toml::from_str(
        "id = \"old\"\nname = \"Old\"\nprovider_kind = \"anthropic\"\nauth_method = \"apikey\"\nbase_url = \"https://api.example\"\n",
    )
    .expect("an old API-key profile still loads");
    let error = profile.require_usable().unwrap_err().to_string();
    assert!(error.contains("Sign in from Settings"), "{error}");

    // A sign-in profile is usable on the official endpoint, never on a saved foreign host.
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

// Failure case: the test builds' loopback stand-in for a sign-in account leaks into shipped
// builds, letting an API key run or an unlisted model reach a sign-in account.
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
        // An API key never runs; a sign-in token never goes to a loopback host.
        assert!(profile.require_usable().is_err());
    }
}

// Failure case: the test seam accepts an API key, so an OpenAI or Anthropic key can run again.
#[cfg(feature = "test-support")]
#[test]
fn the_test_mock_is_a_loopback_sign_in_profile_only() {
    let mock = |provider_kind, auth_method, base_url: &str| ProviderProfile {
        id: "mock".into(),
        name: "Mock".into(),
        provider_kind,
        auth_method,
        base_url: Some(base_url.into()),
    };
    assert!(mock(Provider::OpenAI, AuthMethod::OAuth, "http://127.0.0.1:9/v1").is_test_mock());
    assert!(mock(Provider::Anthropic, AuthMethod::OAuth, "http://localhost:9").is_test_mock());
    assert!(!mock(
        Provider::OpenAI,
        AuthMethod::ApiKey,
        "http://127.0.0.1:9/v1"
    )
    .is_test_mock());
    assert!(!mock(
        Provider::OpenAI,
        AuthMethod::OAuth,
        "https://proxy.example/v1"
    )
    .is_test_mock());
    assert!(!mock(
        Provider::OpenRouter,
        AuthMethod::ApiKey,
        "http://127.0.0.1:9"
    )
    .is_test_mock());
    // Failure case: a loopback-looking prefix hides a remote host in the userinfo.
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

fn sign_in(provider_kind: Provider, base_url: Option<&str>) -> ProviderProfile {
    ProviderProfile {
        id: "acct".into(),
        name: "Account".into(),
        provider_kind,
        auth_method: AuthMethod::OAuth,
        base_url: base_url.map(str::to_owned),
    }
}

// Failure case: a subscription token is sent to a host the provider does not own.
#[test]
fn a_sign_in_token_goes_only_to_the_official_host() {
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

    assert!(Provider::Antigravity
        .check_connection(&AuthMethod::Cli)
        .is_ok());
    assert!(Provider::Antigravity
        .check_connection(&AuthMethod::ApiKey)
        .is_err());
    assert!(Provider::OpenAI.check_connection(&AuthMethod::Cli).is_ok());
    assert!(Provider::Anthropic
        .check_connection(&AuthMethod::Cli)
        .is_ok());
    assert!(Provider::OpenCode
        .check_connection(&AuthMethod::Cli)
        .is_ok());
    assert!(Provider::OpenRouter
        .check_connection(&AuthMethod::Cli)
        .is_err());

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
