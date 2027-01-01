use rushdino_common::config::Provider;
use rushdino_server::auth::{
    flows::{anthropic, openai, openrouter},
    local_callback,
    pkce::parse_token_json,
    start, supports_sign_in,
};

#[test]
fn openai_flow_builds_auth_url_checks_state_and_formats_token_params() {
    let login = openai::start_login();
    assert!(!login.verifier.is_empty());
    assert!(!login.state.is_empty());
    assert!(
        login
            .auth_url
            .contains("https://auth.openai.com/oauth/authorize")
    );
    assert!(login.auth_url.contains("code_challenge="));
    assert!(login.auth_url.contains(&format!("state={}", login.state)));

    let code = openai::extract_code(
        "http://localhost:1455/auth/callback?code=abc123&state=expected",
        "expected",
    )
    .unwrap();
    assert_eq!(code, "abc123");

    let err = openai::extract_code(
        "http://localhost:1455/auth/callback?code=abc123&state=wrong",
        "expected",
    )
    .unwrap_err();
    assert!(err.to_string().contains("state mismatch"));

    let exchange = openai::build_exchange_params("abc123", &login.verifier);
    assert!(exchange.contains(&("grant_type", "authorization_code")));
    assert!(exchange.contains(&("code", "abc123")));
    assert!(exchange.contains(&("code_verifier", login.verifier.as_str())));

    let refresh = openai::build_refresh_params("oa-refresh");
    assert!(refresh.contains(&("grant_type", "refresh_token")));
    assert!(refresh.contains(&("refresh_token", "oa-refresh")));

    let tokens = parse_token_json(
        "OpenAI token exchange",
        r#"{"access_token":"oa-access","refresh_token":"oa-refresh","expires_in":3600}"#,
    )
    .unwrap();
    assert_eq!(tokens.access_token, "oa-access");
    assert_eq!(tokens.refresh_token, "oa-refresh");
}

#[test]
fn anthropic_flow_uses_verifier_as_state_and_formats_json_bodies() {
    let login = anthropic::start_login();
    assert_eq!(login.state, login.verifier);
    assert!(login.auth_url.contains("https://claude.ai/oauth/authorize"));
    assert!(
        login
            .auth_url
            .contains(&format!("state={}", login.verifier))
    );

    for input in [
        "abc123#my-verifier",
        "abc123",
        "https://platform.claude.com/oauth/code/callback?code=abc123&state=my-verifier",
    ] {
        assert_eq!(
            anthropic::extract_code(input, "my-verifier").unwrap(),
            "abc123"
        );
    }

    for (bad, want) in [
        ("abc123#wrong-state", "state mismatch"),
        (
            "https://platform.claude.com/oauth/code/callback?code=abc123&state=wrong-state",
            "state mismatch",
        ),
        ("   ", "No authorization code"),
    ] {
        let err = anthropic::extract_code(bad, "my-verifier").unwrap_err();
        assert!(err.to_string().contains(want), "{bad}: {err}");
    }

    let exchange = anthropic::build_exchange_body("abc123", "my-verifier");
    assert_eq!(exchange["grant_type"], "authorization_code");
    assert_eq!(exchange["code"], "abc123");
    assert_eq!(exchange["state"], "my-verifier");
    assert_eq!(exchange["code_verifier"], "my-verifier");

    let refresh = anthropic::build_refresh_body("cl-refresh");
    assert_eq!(refresh["grant_type"], "refresh_token");
    assert_eq!(refresh["refresh_token"], "cl-refresh");
}

#[test]
fn openrouter_flow_validates_loopback_callback_errors_and_parses_key() {
    assert!(openrouter::start_login("https://evil.example/openrouter/callback", "st").is_err());
    assert!(openrouter::start_login("http://localhost:8080/openrouter/callback", "   ").is_err());

    let callback = "http://localhost:43210/openrouter/callback";
    let pending = openrouter::start_login(callback, "state-123").unwrap();
    assert!(pending.auth_url.starts_with("https://openrouter.ai/auth"));

    assert!(
        openrouter::parse_redirect(
            "http://localhost:43210/openrouter/callback?code=abc&state=wrong",
            callback,
            &pending.state,
        )
        .is_err()
    );

    assert!(
        openrouter::parse_redirect(
            "http://localhost:9999/openrouter/callback?code=abc&state=state-123",
            callback,
            &pending.state,
        )
        .is_err()
    );

    let denied = openrouter::parse_redirect(
        "http://localhost:43210/openrouter/callback?error=access_denied&error_description=User%20denied&state=state-123",
        callback,
        &pending.state,
    )
    .unwrap_err()
    .to_string();
    assert!(denied.contains("cancelled or denied"), "{denied}");
    assert!(denied.contains("User denied"), "{denied}");

    let mismatched = openrouter::parse_redirect(
        "http://localhost:43210/openrouter/callback?error=access_denied&state=wrong",
        callback,
        &pending.state,
    )
    .unwrap_err()
    .to_string();
    assert!(mismatched.contains("state mismatch"), "{mismatched}");

    let code = openrouter::parse_redirect(
        &format!("{callback}?code=code-xyz&state=state-123"),
        callback,
        &pending.state,
    )
    .unwrap();
    assert_eq!(code, "code-xyz");

    assert_eq!(
        openrouter::parse_key_json(r#"{"key":"sk-or-v1-test"}"#).unwrap(),
        "sk-or-v1-test"
    );
    assert!(openrouter::parse_key_json(r#"{"key":"   "}"#).is_err());
}

#[test]
fn sign_in_facade_reports_capabilities_and_callbacks() {
    assert!(supports_sign_in(&Provider::OpenAI));
    assert!(supports_sign_in(&Provider::Anthropic));
    assert!(!supports_sign_in(&Provider::OpenRouter));
    assert!(!supports_sign_in(&Provider::Vercel));

    assert_eq!(
        local_callback(&Provider::OpenAI),
        Some((1455, "/auth/callback".to_owned()))
    );
    assert_eq!(local_callback(&Provider::Anthropic), None);

    assert!(start(&Provider::OpenAI).is_ok());
    assert!(start(&Provider::Anthropic).is_ok());
    assert!(start(&Provider::OpenRouter).is_err());
}
