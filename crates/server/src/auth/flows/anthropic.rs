//! Anthropic / Claude OAuth PKCE sign-in and JSON token refresh flow.
use rushdino_common::{AppError, Result};
use serde_json::{Value, json};

use super::{OAuthTokens, PendingOAuthLogin};
use crate::{
    auth::pkce::{generate_pkce, oauth_http_client, parse_redirect_input, parse_token_response},
    constants::{
        ANTHROPIC_AUTHORIZE_URL as AUTHORIZE_URL, ANTHROPIC_CLIENT_ID as CLIENT_ID,
        ANTHROPIC_REDIRECT_URI as REDIRECT_URI, ANTHROPIC_SCOPE as SCOPE,
        ANTHROPIC_TOKEN_URL as TOKEN_URL,
    },
};

pub fn start_login() -> PendingOAuthLogin {
    let (verifier, challenge) = generate_pkce();
    let mut url = url::Url::parse(AUTHORIZE_URL).expect("static Anthropic authorize URL is valid");
    url.query_pairs_mut()
        .append_pair("code", "true")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &verifier);

    PendingOAuthLogin {
        state: verifier.clone(),
        verifier,
        auth_url: url.to_string(),
    }
}

pub fn extract_code(input: &str, verifier: &str) -> Result<String> {
    let trimmed = input.trim();
    if let Some((code, state)) = trimmed.split_once('#') {
        if state != verifier {
            return Err(AppError::Provider(
                "OAuth state mismatch — possible CSRF attack. Please restart the login.".into(),
            ));
        }
        return Ok(code.to_owned());
    }
    let parsed = parse_redirect_input(trimmed);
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

pub fn build_exchange_body(code: &str, verifier: &str) -> Value {
    json!({
        "grant_type": "authorization_code",
        "client_id": CLIENT_ID,
        "code": code,
        "state": verifier,
        "redirect_uri": REDIRECT_URI,
        "code_verifier": verifier,
    })
}

pub fn build_refresh_body(refresh_token: &str) -> Value {
    json!({
        "grant_type": "refresh_token",
        "client_id": CLIENT_ID,
        "refresh_token": refresh_token,
    })
}

pub async fn exchange_code(code: &str, verifier: &str) -> Result<OAuthTokens> {
    post_json(
        "Anthropic token exchange",
        build_exchange_body(code, verifier),
    )
    .await
}

pub async fn refresh_token(refresh_token: &str) -> Result<OAuthTokens> {
    post_json("Anthropic token refresh", build_refresh_body(refresh_token)).await
}

async fn post_json(label: &str, body: Value) -> Result<OAuthTokens> {
    let client = oauth_http_client()?;
    let response = client
        .post(TOKEN_URL)
        .json(&body)
        .send()
        .await
        .map_err(|e| AppError::Provider(format!("{label} request failed: {e}")))?;
    parse_token_response(label, response).await
}
