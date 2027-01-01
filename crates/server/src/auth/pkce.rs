//! Shared PKCE primitives, redirect query parsing, and OAuth token HTTP helpers.
use std::{collections::HashMap, sync::OnceLock, time::Duration};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, Response, redirect::Policy};
use rushdino_common::{AppError, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{auth::flows::OAuthTokens, constants::OAUTH_HTTP_TIMEOUT as HTTP_TIMEOUT};

/// Parsed `code` and optional `state` extracted from a pasted redirect URL or query string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectInput {
    pub code: Option<String>,
    pub state: Option<String>,
}

/// Generates a random PKCE `(verifier, S256 challenge)` pair.
pub fn generate_pkce() -> (String, String) {
    let verifier_bytes: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
    let verifier = URL_SAFE_NO_PAD.encode(&verifier_bytes);
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(hasher.finalize().as_slice());
    (verifier, challenge)
}

/// Generates a random 128-bit hex OAuth `state` parameter.
pub fn random_state() -> String {
    let bytes: Vec<u8> = (0..16).map(|_| rand::random::<u8>()).collect();
    hex::encode(bytes)
}

/// Parses an OAuth redirect URL, query fragment (`code=...&state=...`), or bare code.
pub fn parse_redirect_input(input: &str) -> RedirectInput {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return RedirectInput {
            code: None,
            state: None,
        };
    }
    if let Ok(url) = url::Url::parse(trimmed) {
        let code = url
            .query_pairs()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.into_owned());
        let state = url
            .query_pairs()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.into_owned());
        return RedirectInput { code, state };
    }
    if trimmed.contains('=') {
        let pairs: HashMap<_, _> = url::form_urlencoded::parse(trimmed.as_bytes()).collect();
        return RedirectInput {
            code: pairs.get("code").map(|v| v.to_string()),
            state: pairs.get("state").map(|v| v.to_string()),
        };
    }
    RedirectInput {
        code: Some(trimmed.to_owned()),
        state: None,
    }
}

/// Shared pooled HTTP client for OAuth token exchange and refresh requests.
pub(crate) fn oauth_http_client() -> Result<Client> {
    static CLIENT: OnceLock<std::result::Result<Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .timeout(HTTP_TIMEOUT)
                .redirect(Policy::none())
                .tcp_nodelay(true)
                .pool_idle_timeout(Some(Duration::from_secs(90)))
                .build()
                .map_err(|_| "OAuth HTTP client is unavailable".to_owned())
        })
        .clone()
        .map_err(AppError::Provider)
}

#[derive(Deserialize)]
struct OAuthTokenPayload {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

/// Parses an OAuth JSON token payload into [`OAuthTokens`].
pub fn parse_token_json(label: &str, body: &str) -> Result<OAuthTokens> {
    let payload: OAuthTokenPayload = serde_json::from_str(body)
        .map_err(|e| AppError::Provider(format!("{label} parse error: {e}")))?;
    let now = rushdino_common::time::unix_secs() as i64;
    Ok(OAuthTokens {
        access_token: payload.access_token,
        refresh_token: payload.refresh_token,
        expires_at: now + payload.expires_in as i64,
    })
}

/// Validates an HTTP OAuth token response and converts it into [`OAuthTokens`].
pub(crate) async fn parse_token_response(label: &str, response: Response) -> Result<OAuthTokens> {
    let status = response.status();
    let body = response
        .text()
        .await
        .unwrap_or_else(|e| format!("<failed to read body: {e}>"));
    if !status.is_success() {
        return Err(AppError::Provider(format!(
            "{label} failed ({status}): {body}"
        )));
    }
    parse_token_json(label, &body)
}
