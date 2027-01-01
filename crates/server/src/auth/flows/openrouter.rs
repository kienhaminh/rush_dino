//! OpenRouter PKCE browser authorization flow that exchanges a redirect code for an API key.
use rushdino_common::{AppError, Result};
use serde::Deserialize;

use super::PendingOAuthLogin;
use crate::{
    auth::pkce::{generate_pkce, oauth_http_client},
    constants::OPENROUTER_MAX_STATE_LENGTH as MAX_STATE_LENGTH,
};

pub use crate::constants::{
    OPENROUTER_AUTHORIZATION_URL as AUTHORIZATION_URL, OPENROUTER_TOKEN_URL as TOKEN_URL,
};

#[derive(Deserialize)]
struct KeyResponse {
    key: String,
}

/// Starts an OpenRouter PKCE flow after validating the loopback callback URL and state.
pub fn start_login(callback_url: &str, state: &str) -> Result<PendingOAuthLogin> {
    validate_callback_url(callback_url)?;
    if state.trim().is_empty() || state.len() > MAX_STATE_LENGTH {
        return Err(AppError::Validation(
            "OpenRouter OAuth state is missing or too long".into(),
        ));
    }
    let (verifier, challenge) = generate_pkce();
    let mut auth_url =
        url::Url::parse(AUTHORIZATION_URL).expect("static OpenRouter authorize URL is valid");
    auth_url
        .query_pairs_mut()
        .append_pair("callback_url", callback_url)
        .append_pair("state", state)
        .append_pair("key_label", "RushDino")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");

    Ok(PendingOAuthLogin {
        verifier,
        state: state.to_owned(),
        auth_url: auth_url.to_string(),
    })
}

/// Validates an OpenRouter redirect URL against `pending` and exchanges its code for an API key.
pub async fn complete_login(
    pending: &PendingOAuthLogin,
    callback_url: &str,
    redirect_url: &str,
    token_url: Option<&str>,
) -> Result<String> {
    let code = parse_redirect(redirect_url, callback_url, &pending.state)?;
    exchange_code(token_url.unwrap_or(TOKEN_URL), &code, &pending.verifier).await
}

/// Parses an OpenRouter key exchange JSON response body.
pub fn parse_key_json(body: &str) -> Result<String> {
    let parsed: KeyResponse = serde_json::from_str(body).map_err(|_| {
        AppError::Provider("OpenRouter token exchange returned an invalid response".into())
    })?;
    if parsed.key.trim().is_empty() {
        return Err(AppError::Provider(
            "OpenRouter token exchange returned no API key".into(),
        ));
    }
    Ok(parsed.key)
}

async fn exchange_code(token_url: &str, code: &str, verifier: &str) -> Result<String> {
    let client = oauth_http_client()?;
    let response = client
        .post(token_url)
        .json(&serde_json::json!({
            "code": code,
            "code_verifier": verifier,
            "code_challenge_method": "S256"
        }))
        .send()
        .await
        .map_err(|_| AppError::Provider("OpenRouter token exchange failed".into()))?;

    if !response.status().is_success() {
        return Err(AppError::Provider(format!(
            "OpenRouter token exchange failed ({})",
            response.status()
        )));
    }
    let body = response.text().await.map_err(|_| {
        AppError::Provider("OpenRouter token exchange returned an invalid response".into())
    })?;
    parse_key_json(&body)
}

fn validate_callback_url(callback_url: &str) -> Result<()> {
    let url = url::Url::parse(callback_url)
        .map_err(|_| AppError::Validation("Invalid OpenRouter OAuth callback URL".into()))?;
    let port = url.port();
    let expected = port.map(|port| format!("http://localhost:{port}/openrouter/callback"));
    if url.scheme() != "http"
        || url.host_str() != Some("localhost")
        || port.is_none_or(|port| port == 0)
        || url.username() != ""
        || url.password().is_some()
        || url.path() != "/openrouter/callback"
        || url.query().is_some()
        || url.fragment().is_some()
        || expected.as_deref() != Some(callback_url)
    {
        return Err(AppError::Validation(
            "OpenRouter OAuth callback must be http://localhost:<port>/openrouter/callback".into(),
        ));
    }
    Ok(())
}

pub fn parse_redirect(
    redirect_url: &str,
    callback_url: &str,
    expected_state: &str,
) -> Result<String> {
    let (base, _) = redirect_url.split_once('?').ok_or_else(invalid_redirect)?;
    if base != callback_url {
        return Err(invalid_redirect());
    }
    let url = url::Url::parse(redirect_url).map_err(|_| invalid_redirect())?;
    if url.fragment().is_some() || url.username() != "" || url.password().is_some() {
        return Err(invalid_redirect());
    }

    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut error_description = None;
    let mut error_uri = None;
    for (key, value) in url.query_pairs() {
        let slot = match key.as_ref() {
            "code" => &mut code,
            "state" => &mut state,
            "error" => &mut error,
            "error_description" => &mut error_description,
            "error_uri" => &mut error_uri,
            _ => return Err(invalid_redirect()),
        };
        if slot.replace(value.into_owned()).is_some() {
            return Err(invalid_redirect());
        }
    }

    if let Some(err) = error.and_then(|e| sanitize_param(&e)) {
        if let Some(st) = state.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && st != expected_state
        {
            return Err(AppError::Validation(
                "OpenRouter OAuth state mismatch. Start again.".into(),
            ));
        }
        let detail = error_description.and_then(|d| sanitize_param(&d));
        let message = match (err.as_str(), detail) {
            ("access_denied", Some(desc)) => {
                format!("OpenRouter authorization was cancelled or denied: {desc}")
            }
            ("access_denied", None) => {
                "OpenRouter authorization was cancelled or denied.".to_owned()
            }
            (_, Some(desc)) => format!("OpenRouter authorization failed ({err}): {desc}"),
            (_, None) => format!("OpenRouter authorization failed ({err})."),
        };
        return Err(AppError::Validation(message));
    }

    let code = code
        .filter(|c| !c.is_empty())
        .ok_or_else(invalid_redirect)?;
    let state = state
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid_redirect)?;
    if state != expected_state {
        return Err(AppError::Validation(
            "OpenRouter OAuth state mismatch. Start again.".into(),
        ));
    }
    Ok(code)
}

fn sanitize_param(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.chars().take(160).collect())
    }
}

fn invalid_redirect() -> AppError {
    AppError::Validation("Invalid OpenRouter OAuth redirect URL".into())
}
