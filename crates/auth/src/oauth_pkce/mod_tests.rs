use super::{extract_authorization_code, start_login};

#[test]
fn start_login_builds_pending_session() {
    let login = start_login();

    assert!(!login.verifier.is_empty());
    assert!(!login.state.is_empty());
    assert!(login
        .auth_url
        .contains("https://auth.openai.com/oauth/authorize"));
    assert!(login.auth_url.contains("code_challenge="));
    assert!(login.auth_url.contains(&format!("state={}", login.state)));
}

#[test]
fn extract_authorization_code_checks_the_redirect_state() {
    for (input, expected) in [
        (
            "http://localhost:1455/auth/callback?code=abc123&state=expected-state",
            Ok("abc123"),
        ),
        (
            "http://localhost:1455/auth/callback?code=abc123&state=wrong-state",
            Err("state mismatch"),
        ),
    ] {
        match (
            extract_authorization_code(input, "expected-state"),
            expected,
        ) {
            (Ok(code), Ok(want)) => assert_eq!(code, want, "{input}"),
            (Err(error), Err(message)) => {
                assert!(error.to_string().contains(message), "{input}: {error}")
            }
            (actual, _) => panic!("{input}: unexpected {actual:?}"),
        }
    }
}
