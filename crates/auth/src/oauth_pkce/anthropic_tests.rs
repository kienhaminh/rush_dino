use super::{extract_anthropic_code, start_anthropic_login};

#[test]
fn start_anthropic_login_sets_state_to_verifier() {
    let login = start_anthropic_login();
    assert_eq!(login.state, login.verifier);
    assert!(login.auth_url.contains("https://claude.ai/oauth/authorize"));
    assert!(login.auth_url.contains("code_challenge="));
    assert!(login
        .auth_url
        .contains(&format!("state={}", login.verifier)));
}

#[test]
fn extract_anthropic_code_accepts_bare_or_state_checked_codes() {
    for input in [
        "abc123#my-verifier",
        "abc123",
        "https://platform.claude.com/oauth/code/callback?code=abc123&state=my-verifier",
    ] {
        let code = extract_anthropic_code(input, "my-verifier").expect(input);
        assert_eq!(code, "abc123");
    }
}

#[test]
fn extract_anthropic_code_rejects_bad_input() {
    for (input, message) in [
        ("abc123#wrong-state", "state mismatch"),
        (
            "https://platform.claude.com/oauth/code/callback?code=abc123&state=wrong-state",
            "state mismatch",
        ),
        ("   ", "No authorization code"),
    ] {
        let error = extract_anthropic_code(input, "my-verifier").expect_err(input);
        assert!(error.to_string().contains(message), "{input}: {error}");
    }
}
