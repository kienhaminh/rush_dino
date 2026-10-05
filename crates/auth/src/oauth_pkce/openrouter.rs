use std::time::Duration;

use reqwest::{redirect::Policy, Client};
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use super::{pkce::generate_pkce, PendingOAuthLogin};

pub const AUTHORIZATION_URL: &str = "https://openrouter.ai/auth";
pub const TOKEN_URL: &str = "https://openrouter.ai/api/v1/auth/keys";
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
struct KeyResponse {
    key: String,
}

pub fn start_openrouter_login(callback_url: &str, state: &str) -> PendingOAuthLogin {
    let (verifier, challenge) = generate_pkce();
    let mut auth_url = url::Url::parse(AUTHORIZATION_URL).expect("static URL is valid");
    auth_url
        .query_pairs_mut()
        .append_pair("callback_url", callback_url)
        .append_pair("state", state)
        .append_pair("key_label", "RushDino")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");

    PendingOAuthLogin {
        verifier,
        state: state.to_owned(),
        auth_url: auth_url.to_string(),
    }
}

pub async fn exchange_openrouter_code(
    token_url: &str,
    code: &str,
    verifier: &str,
) -> Result<String> {
    let exchange_client = Client::builder()
        .timeout(EXCHANGE_TIMEOUT)
        .redirect(Policy::none())
        .build()
        .map_err(|_| AppError::Provider("OpenRouter token exchange is unavailable".into()))?;
    let response = exchange_client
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

    let response: KeyResponse = response.json().await.map_err(|_| {
        AppError::Provider("OpenRouter token exchange returned an invalid response".into())
    })?;
    if response.key.trim().is_empty() {
        return Err(AppError::Provider(
            "OpenRouter token exchange returned no API key".into(),
        ));
    }
    Ok(response.key)
}
