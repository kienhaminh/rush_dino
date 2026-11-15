use reqwest::Client;
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use super::pkce::generate_pkce;
use super::token::OAuthTokens;
use super::PendingOAuthLogin;

const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const AUTHORIZE_URL: &str = "https://claude.ai/oauth/authorize";
const TOKEN_URL: &str = "https://platform.claude.com/v1/oauth/token";
const REDIRECT_URI: &str = "https://platform.claude.com/oauth/code/callback";
const SCOPE: &str = "org:create_api_key user:profile user:inference";

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

fn build_auth_url(challenge: &str, verifier: &str) -> String {
    let mut url = url::Url::parse(AUTHORIZE_URL).expect("static URL is valid");
    url.query_pairs_mut()
        // "code=true" is an Anthropic-specific required parameter for the authorization flow
        .append_pair("code", "true")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", verifier); // state == verifier for Anthropic
    url.to_string()
}

pub fn start_anthropic_login() -> PendingOAuthLogin {
    let (verifier, challenge) = generate_pkce();
    let auth_url = build_auth_url(&challenge, &verifier);
    PendingOAuthLogin {
        state: verifier.clone(), // state == verifier for Anthropic
        verifier,
        auth_url,
    }
}

pub fn extract_anthropic_code(input: &str, verifier: &str) -> Result<String> {
    let trimmed = input.trim();
    if let Some((code, state)) = trimmed.split_once('#') {
        if state != verifier {
            return Err(AppError::Provider(
                "OAuth state mismatch — possible CSRF attack. Please restart the login.".into(),
            ));
        }
        return Ok(code.to_owned());
    }
    let parsed = super::parse_redirect_input(trimmed);
    if parsed
        .state
        .as_deref()
        .is_some_and(|state| state != verifier)
    {
        return Err(AppError::Provider(
            "OAuth state mismatch. Please restart the login.".into(),
        ));
    }
    parsed
        .code
        .filter(|code| !code.is_empty())
        .ok_or_else(|| AppError::Provider("No authorization code provided.".into()))
}

async fn post_token_request(client: &Client, body: serde_json::Value) -> Result<OAuthTokens> {
    let res = client
        .post(super::token_url(
            "RUSHDINO_ANTHROPIC_OAUTH_TOKEN_URL",
            TOKEN_URL,
        ))
        // Anthropic token endpoint requires JSON body, not form-encoded (unlike standard OAuth 2.0)
        .json(&body)
        .send()
        .await
        .map_err(|e| AppError::Provider(format!("Anthropic token request failed: {e}")))?;

    if !res.status().is_success() {
        let status = res.status();
        let text = res
            .text()
            .await
            .unwrap_or_else(|e| format!("<failed to read body: {e}>"));
        return Err(AppError::Provider(format!(
            "Anthropic token request failed ({status}): {text}"
        )));
    }

    let token: TokenResponse = res
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("Anthropic token parse error: {e}")))?;

    let now = rushdino_common::time::unix_secs() as i64;

    Ok(OAuthTokens {
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        expires_at: now + token.expires_in as i64,
    })
}

pub async fn complete_anthropic_login(
    client: &Client,
    code: &str,
    verifier: &str,
) -> Result<OAuthTokens> {
    let body = serde_json::json!({
        "grant_type": "authorization_code",
        "client_id": CLIENT_ID,
        "code": code,
        "state": verifier,
        "redirect_uri": REDIRECT_URI,
        "code_verifier": verifier,
    });
    post_token_request(client, body).await
}

pub async fn refresh_anthropic_token(client: &Client, refresh_token: &str) -> Result<OAuthTokens> {
    let body = serde_json::json!({
        "grant_type": "refresh_token",
        "client_id": CLIENT_ID,
        "refresh_token": refresh_token,
    });
    post_token_request(client, body).await
}

#[cfg(test)]
mod tests {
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
}
