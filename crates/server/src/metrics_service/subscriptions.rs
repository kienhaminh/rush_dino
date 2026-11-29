use chrono::Utc;
use futures::{stream, StreamExt};
use rushdino_common::{
    config::{AuthMethod, CredentialsConfig, Provider},
    AppError, Result,
};
use rushdino_providers::{
    subscription_quota::{self, QuotaCredits, QuotaWindow, SubscriptionQuotaSnapshot},
    types::{AnthropicAuth, OpenAIAuth, ProviderConfig},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::{provider_runtime::provider_config_from_profile, state::AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionMetrics {
    profile_id: String,
    profile_name: String,
    provider: String,
    plan_type: Option<String>,
    status: String,
    observed_at: Option<String>,
    error: Option<String>,
    windows: Vec<QuotaWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    credits: Option<QuotaCredits>,
}

/// How often the server refreshes subscription quota with no Metrics screen open.
pub const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Collects subscription quota now and then every `every`, so Metrics is current when it opens.
pub fn spawn_refresh(state: AppState, every: std::time::Duration) {
    tokio::spawn(async move {
        loop {
            if let Err(error) = collect(&state).await {
                tracing::warn!(%error, "subscription quota refresh failed");
            }
            tokio::time::sleep(every).await;
        }
    });
}

pub async fn collect(state: &AppState) -> Result<Vec<SubscriptionMetrics>> {
    let config = state.config();
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let mut pending = Vec::new();
    let mut output = Vec::new();
    for profile in &config.profiles {
        if profile.auth_method != AuthMethod::OAuth {
            continue;
        }
        let mut entry = SubscriptionMetrics {
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            provider: match profile.provider_kind {
                Provider::OpenAI => "openai",
                _ => "anthropic",
            }
            .into(),
            plan_type: None,
            status: "disconnected".into(),
            observed_at: None,
            error: None,
            windows: Vec::new(),
            credits: None,
        };
        let connected = credentials
            .profiles
            .get(&profile.id)
            .is_some_and(|secrets| {
                secrets
                    .access_token
                    .as_deref()
                    .is_some_and(|token| !token.trim().is_empty())
            });
        if !connected {
            sqlx::query("DELETE FROM subscription_quota_cache WHERE profile_id = ?")
                .bind(&profile.id)
                .execute(state.pool().as_ref())
                .await?;
            output.push(entry);
            continue;
        }
        // A quota request runs no model, so any id fills the provider config's slot.
        let model = config.chat_model_for(&profile.id).unwrap_or("quota");
        match provider_config_from_profile(
            &config,
            &mut credentials,
            &state.credentials_path,
            profile,
            model,
        )
        .await
        {
            Ok(mut resolved) => {
                if let ProviderConfig::OpenAI { base_url, .. } = &mut resolved {
                    *base_url = profile.base_url.clone();
                }
                pending.push((entry, resolved));
            }
            Err(_) => {
                entry.status = "unavailable".into();
                entry.error = Some("Unable to resolve OAuth credentials".into());
                output.push(entry);
            }
        }
    }
    let results = stream::iter(pending)
        .map(|(entry, resolved)| refresh(state, entry, resolved))
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    for result in results {
        output.push(result?);
    }
    output.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));
    Ok(output)
}

async fn refresh(
    state: &AppState,
    mut entry: SubscriptionMetrics,
    config: ProviderConfig,
) -> Result<SubscriptionMetrics> {
    let (token, endpoint) = match &config {
        ProviderConfig::OpenAI {
            auth: OpenAIAuth::Codex { access_token },
            base_url,
            ..
        } => (access_token.clone(), base_url.as_deref().unwrap_or("")),
        ProviderConfig::Anthropic {
            auth: auth @ (AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. }),
            base_url,
            ..
        } => (auth.oauth_token().await?, base_url.as_deref().unwrap_or("")),
        _ => unreachable!(),
    };
    let mut hash = Sha256::new();
    for part in [entry.provider.as_str(), token.as_str(), endpoint] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    let fingerprint = format!("{:x}", hash.finalize());
    let now = Utc::now().timestamp();
    let pool = state.pool();
    let claimed = sqlx::query("INSERT INTO subscription_quota_cache (profile_id, fingerprint, attempted_at) VALUES (?, ?, ?) ON CONFLICT(profile_id) DO UPDATE SET fingerprint=excluded.fingerprint, attempted_at=excluded.attempted_at, snapshot=CASE WHEN fingerprint=excluded.fingerprint THEN snapshot ELSE NULL END, observed_at=CASE WHEN fingerprint=excluded.fingerprint THEN observed_at ELSE NULL END, last_error=CASE WHEN fingerprint=excluded.fingerprint THEN last_error ELSE NULL END WHERE fingerprint != excluded.fingerprint OR attempted_at <= ?")
        .bind(&entry.profile_id).bind(&fingerprint).bind(now).bind(now - 60).execute(pool.as_ref()).await?.rows_affected() > 0;
    if claimed {
        let (snapshot, error) = match subscription_quota::fetch(&config).await {
            Ok(snapshot) => (
                Some(serde_json::to_string(&snapshot).map_err(|_| {
                    AppError::Provider("Unable to cache subscription quota".into())
                })?),
                None,
            ),
            Err(error) => (None, Some(error.to_string())),
        };
        sqlx::query("UPDATE subscription_quota_cache SET snapshot=COALESCE(?, snapshot), observed_at=CASE WHEN ? IS NOT NULL THEN ? ELSE observed_at END, last_error=? WHERE profile_id=? AND fingerprint=? AND attempted_at=?")
            .bind(&snapshot).bind(&snapshot).bind(Utc::now().to_rfc3339()).bind(error).bind(&entry.profile_id).bind(&fingerprint).bind(now).execute(pool.as_ref()).await?;
    }
    let row = sqlx::query("SELECT snapshot, observed_at, last_error FROM subscription_quota_cache WHERE profile_id=? AND fingerprint=?").bind(&entry.profile_id).bind(&fingerprint).fetch_optional(pool.as_ref()).await?;
    entry.status = "unavailable".into();
    if let Some(row) = row {
        entry.error = row.try_get("last_error")?;
        entry.observed_at = row.try_get("observed_at")?;
        let snapshot: Option<String> = row.try_get("snapshot")?;
        if let Some(snapshot) =
            snapshot.and_then(|json| serde_json::from_str::<SubscriptionQuotaSnapshot>(&json).ok())
        {
            entry.plan_type = snapshot.plan_type;
            entry.windows = snapshot.windows;
            entry.credits = snapshot.credits;
            entry.status = if entry.error.is_some() {
                "stale"
            } else {
                "available"
            }
            .into();
        }
    }
    Ok(entry)
}
