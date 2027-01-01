//! OpenAI Codex OAuth PKCE sign-in and token refresh flow.
use rushdino_common::{AppError, Result};

use super::{OAuthTokens, PendingOAuthLogin};
use crate::{
    auth::pkce::{
        generate_pkce, oauth_http_client, parse_redirect_input, parse_token_response, random_state,
    },
    constants::{
        OPENAI_AUTHORIZE_URL as AUTHORIZE_URL, OPENAI_CLIENT_ID as CLIENT_ID,
        OPENAI_SCOPE as SCOPE, OPENAI_TOKEN_URL as TOKEN_URL,
    },
};

/// Loopback callback registered with OpenAI's Codex OAuth client ID.
pub use crate::constants::OPENAI_REDIRECT_URI as REDIRECT_URI;

pub fn start_login() -> PendingOAuthLogin {
    let (verifier, challenge) = generate_pkce();
    let state = random_state();
    let mut url = url::Url::parse(AUTHORIZE_URL).expect("static OpenAI authorize URL is valid");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("id_token_add_organizations", "true")
        .append_pair("codex_cli_simplified_flow", "true")
        .append_pair("originator", "pi");

    PendingOAuthLogin {
        verifier,
        state,
        auth_url: url.to_string(),
    }
}

pub fn extract_code(input: &str, expected_state: &str) -> Result<String> {
    let parsed = parse_redirect_input(input);
    if parsed
        .state
        .as_deref()
        .is_some_and(|state| state != expected_state)
    {
        return Err(AppError::Provider(
            "OAuth state mismatch — possible CSRF attack. Please restart the login.".into(),
        ));
    }
    parsed
        .code
        .filter(|code| !code.is_empty())
        .ok_or_else(|| AppError::Provider("No authorization code found in pasted input".into()))
}

pub fn build_exchange_params<'a>(code: &'a str, verifier: &'a str) -> [(&'static str, &'a str); 5] {
    [
        ("grant_type", "authorization_code"),
        ("client_id", CLIENT_ID),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", REDIRECT_URI),
    ]
}

pub fn build_refresh_params(refresh_token: &str) -> [(&'static str, &str); 3] {
    [
        ("grant_type", "refresh_token"),
        ("client_id", CLIENT_ID),
        ("refresh_token", refresh_token),
    ]
}

pub async fn exchange_code(code: &str, verifier: &str) -> Result<OAuthTokens> {
    let params = build_exchange_params(code, verifier);
    post_form("OpenAI token exchange", &params).await
}

pub async fn refresh_token(refresh_token: &str) -> Result<OAuthTokens> {
    let params = build_refresh_params(refresh_token);
    post_form("OpenAI token refresh", &params).await
}

async fn post_form(label: &str, params: &[(&str, &str)]) -> Result<OAuthTokens> {
    let client = oauth_http_client()?;
    let response = client
        .post(TOKEN_URL)
        .form(params)
        .send()
        .await
        .map_err(|e| AppError::Provider(format!("{label} request failed: {e}")))?;
    parse_token_response(label, response).await
}
