//! Account-scoped subscription model metadata. Never sends a bearer token to a configured host.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppError, Result,
};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

const TTL: Duration = Duration::from_secs(60);
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_PAGES: usize = 4;
const MAX_CACHE: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UnsupportedReason {
    Endpoint,
    InsufficientScope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SubscriptionModelsOutcome {
    /// Account-advertised order, with the provider's preferred choice first when supplied.
    Available(Vec<String>),
    Unsupported(UnsupportedReason),
    /// The metadata service could not be reached; no model was verified.
    Offline,
}

type CacheKey = (String, &'static str, [u8; 32], String);
type CacheEntry = (Instant, SubscriptionModelsOutcome);

/// A per-runtime cache. Only a one-way token digest, never the token, is retained.
#[derive(Debug, Default)]
pub(crate) struct SubscriptionModelsCache {
    entries: Mutex<HashMap<CacheKey, CacheEntry>>,
}

impl SubscriptionModelsCache {
    pub(crate) async fn models(
        &self,
        profile: &ProviderProfile,
        access_token: &str,
    ) -> Result<SubscriptionModelsOutcome> {
        profile.require_usable()?;
        if profile.auth_method != AuthMethod::OAuth || !profile.provider_kind.signs_in_only() {
            return Err(AppError::Provider(
                "Subscription model metadata requires an OAuth profile".into(),
            ));
        }
        let token = access_token.trim();
        if token.is_empty() {
            return Err(AppError::Provider(
                "Subscription model metadata requires a valid token".into(),
            ));
        }
        #[cfg(any(test, feature = "test-support"))]
        if !profile.is_test_mock() {
            return Ok(SubscriptionModelsOutcome::Unsupported(
                UnsupportedReason::Endpoint,
            ));
        }
        let endpoint = endpoint(profile)?;
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let provider_key = match profile.provider_kind {
            Provider::OpenAI => "openai",
            Provider::Anthropic => "anthropic",
            _ => unreachable!(),
        };
        let key = (profile.id.clone(), provider_key, digest, endpoint.clone());
        {
            let mut entries = self.entries.lock().await;
            entries.retain(|_, (observed, _)| observed.elapsed() < TTL);
            if let Some((_, result)) = entries.get(&key) {
                return Ok(result.clone());
            }
        }
        let result = match tokio::time::timeout(
            Duration::from_secs(15),
            fetch_models(profile, &endpoint, token),
        )
        .await
        {
            Ok(result) => result?,
            Err(_) => SubscriptionModelsOutcome::Offline,
        };
        let mut entries = self.entries.lock().await;
        if entries.len() >= MAX_CACHE {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone())
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(key, (Instant::now(), result.clone()));
        Ok(result)
    }
}

fn endpoint(profile: &ProviderProfile) -> Result<String> {
    // sign_in_endpoint rejects nonofficial hosts. Only an explicitly enabled test mock may
    // override the endpoint; official profile URLs never choose the metadata host.
    let override_url = profile.sign_in_endpoint().map_err(AppError::Provider)?;
    if profile.is_test_mock() {
        let base =
            override_url.ok_or_else(|| AppError::Provider("Missing mock endpoint".into()))?;
        let mut url = reqwest::Url::parse(&base)
            .map_err(|_| AppError::Provider("Invalid mock endpoint".into()))?;
        let prefix = url.path().trim_end_matches('/');
        let path = if prefix.ends_with("/v1") {
            format!("{prefix}/models")
        } else {
            format!("{prefix}/v1/models")
        };
        url.set_path(&path);
        url.set_query(None);
        url.set_fragment(None);
        return Ok(url.into());
    }
    match profile.provider_kind {
        Provider::OpenAI => Ok(rushdino_providers::CHATGPT_MODELS_URL.into()),
        Provider::Anthropic => Ok("https://api.anthropic.com/v1/models".into()),
        _ => Err(AppError::Provider(
            "Unsupported subscription provider".into(),
        )),
    }
}

async fn fetch_models(
    profile: &ProviderProfile,
    endpoint: &str,
    token: &str,
) -> Result<SubscriptionModelsOutcome> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| AppError::Provider("Cannot initialize subscription metadata client".into()))?;
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    let mut total_bytes = 0;
    for page in 0..MAX_PAGES {
        let mut request = if profile.provider_kind == Provider::OpenAI && !profile.is_test_mock() {
            rushdino_providers::chatgpt_models_request(&client, token)?
        } else {
            client.get(endpoint).bearer_auth(token)
        };
        if profile.provider_kind == Provider::Anthropic {
            request = request
                .header("anthropic-version", "2023-06-01")
                .header("anthropic-beta", "oauth-2025-04-20")
                .query(&[("limit", "1000")]);
            if let Some(after) = &cursor {
                request = request.query(&[("after_id", after)]);
            }
        }
        let mut response = match request.send().await {
            Ok(response) => response,
            Err(error) if error.is_connect() || error.is_timeout() => {
                return Ok(SubscriptionModelsOutcome::Offline)
            }
            Err(_) => {
                return Err(AppError::Provider(
                    "Subscription model metadata request failed".into(),
                ))
            }
        };
        let status = response.status();
        let scope_header = response
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("error=\"insufficient_scope\""));
        if status == reqwest::StatusCode::NOT_FOUND
            || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
        {
            return Ok(SubscriptionModelsOutcome::Unsupported(
                UnsupportedReason::Endpoint,
            ));
        }
        let mut body = Vec::new();
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(error) if error.is_timeout() || error.is_connect() => {
                    return Ok(SubscriptionModelsOutcome::Offline)
                }
                Err(_) => {
                    return Err(AppError::Provider(
                        "Subscription model metadata read failed".into(),
                    ))
                }
            };
            total_bytes += chunk.len();
            if total_bytes > MAX_RESPONSE {
                return Err(AppError::Provider(
                    "Subscription model metadata is too large".into(),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let error: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let insufficient_scope = error.get("error").is_some_and(|e| {
                e.as_str() == Some("insufficient_scope")
                    || e.get("code").and_then(|v| v.as_str()) == Some("insufficient_scope")
                    || e.get("type").and_then(|v| v.as_str()) == Some("insufficient_scope")
            });
            if matches!(status.as_u16(), 401 | 403) && (insufficient_scope || scope_header) {
                return Ok(SubscriptionModelsOutcome::Unsupported(
                    UnsupportedReason::InsufficientScope,
                ));
            }
            return Err(AppError::Provider(format!(
                "Subscription model metadata returned HTTP {status}"
            )));
        }
        let json: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|_| AppError::Provider("Invalid subscription model metadata".into()))?;
        match profile.provider_kind {
            Provider::OpenAI => {
                let models = json
                    .get("models")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| AppError::Provider("Missing subscription model list".into()))?;
                let mut visible = Vec::new();
                for model in models {
                    if model.get("visibility").and_then(|v| v.as_str()) == Some("list") {
                        if let Some(id) = model
                            .get("slug")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .filter(|id| {
                                rushdino_providers::catalog::is_choosable(&Provider::OpenAI, id)
                            })
                        {
                            let preferred = model
                                .get("is_default")
                                .or_else(|| model.get("isDefault"))
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            visible.push((preferred, id));
                        }
                    }
                }
                if visible.is_empty() {
                    let listed = models.iter().filter(|m| m["visibility"] == "list").count();
                    tracing::warn!(
                        returned = models.len(),
                        listed,
                        "ChatGPT catalog has no selectable RushDino model"
                    );
                }
                visible.sort_by_key(|(preferred, _)| !preferred);
                for (_, id) in visible {
                    if !all.iter().any(|existing| existing == id) {
                        all.push(id.to_owned());
                    }
                }
                break;
            }
            Provider::Anthropic => {
                let models = json
                    .get("data")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| AppError::Provider("Missing subscription model list".into()))?;
                for model in models {
                    if let Some(id) = model
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    {
                        if !all.iter().any(|existing| existing == id) {
                            all.push(id.to_owned());
                        }
                    }
                }
                let has_more = json
                    .get("has_more")
                    .and_then(|v| v.as_bool())
                    .ok_or_else(|| {
                        AppError::Provider("Missing subscription model pagination".into())
                    })?;
                if !has_more {
                    break;
                }
                let next = json
                    .get("last_id")
                    .and_then(|v| v.as_str())
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| {
                        AppError::Provider("Invalid subscription model cursor".into())
                    })?;
                if cursor.as_deref() == Some(next) {
                    return Err(AppError::Provider(
                        "Repeated subscription model cursor".into(),
                    ));
                }
                cursor = Some(next.to_owned());
                if page == MAX_PAGES - 1 {
                    return Err(AppError::Provider(
                        "Subscription model list exceeds page limit".into(),
                    ));
                }
            }
            _ => unreachable!(),
        }
    }
    if all.is_empty() {
        return Err(AppError::Provider(
            "Subscription has no available models".into(),
        ));
    }
    Ok(SubscriptionModelsOutcome::Available(all))
}

#[cfg(test)]
#[path = "subscription_models_tests.rs"]
mod tests;
