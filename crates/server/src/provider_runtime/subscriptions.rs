use std::path::{Path, PathBuf};

use chrono::Utc;
use futures::{stream, StreamExt};
use rushdino_common::{
    config::{AuthMethod, CredentialsConfig, Provider, ProviderProfile},
    digest::sha256_null_delimited,
    AppError, Result,
};
use rushdino_providers::{
    subscription_quota::{self, QuotaCredits, QuotaWindow, SubscriptionQuotaSnapshot},
    types::{AnthropicAuth, OpenAIAuth, ProviderConfig},
};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use crate::{
    cli_providers::{check_ready_for_quota, fetch_antigravity_quota, fetch_claude_quota, fetch_codex_quota},
    local_cli::LocalCliProbe,
    provider_runtime::provider_config_from_profile,
    runtime_state::RuntimeState,
    state::AppState,
};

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
#[cfg_attr(not(feature = "test-support"), allow(dead_code))]
pub(crate) fn spawn_refresh(
    state: AppState,
    every: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if let Err(error) = collect_for_runtime(&state.runtime).await {
                tracing::warn!(%error, "subscription quota refresh failed");
            }
            tokio::time::sleep(every).await;
        }
    })
}

fn entry_for_profile(profile: &ProviderProfile) -> SubscriptionMetrics {
    SubscriptionMetrics {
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
    }
}

fn non_empty_access_token<'a>(
    credentials: &'a CredentialsConfig,
    profile_id: &str,
) -> Option<&'a str> {
    credentials
        .profiles
        .get(profile_id)
        .and_then(|secrets| secrets.access_token.as_deref())
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

async fn populate_from_cache(
    pool: &SqlitePool,
    entry: &mut SubscriptionMetrics,
    fingerprint: &str,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT snapshot, observed_at, last_error FROM subscription_quota_cache WHERE profile_id=? AND fingerprint=?",
    )
    .bind(&entry.profile_id)
    .bind(fingerprint)
    .fetch_optional(pool)
    .await?;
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
    Ok(())
}

/// Non-blocking cache read for `GET /api/metrics` and `GET /api/providers/usage`: never performs
/// upstream quota HTTP or OAuth token refresh, while still rejecting stale account snapshots.
pub(crate) async fn read_cached(runtime: &RuntimeState) -> Result<Vec<SubscriptionMetrics>> {
    let config = runtime.config();
    let credentials = runtime.config_store().load_credentials()?;
    let pool = runtime.pool();
    let mut output = Vec::new();
    for profile in &config.profiles {
        if profile.auth_method != AuthMethod::OAuth {
            continue;
        }
        let mut entry = entry_for_profile(profile);
        let Some(token) = non_empty_access_token(&credentials, &profile.id) else {
            output.push(entry);
            continue;
        };
        let endpoint = profile
            .sign_in_endpoint()
            .ok()
            .flatten()
            .unwrap_or_default();
        let fingerprint = sha256_null_delimited(&[entry.provider.as_str(), token, &endpoint]);
        populate_from_cache(pool.as_ref(), &mut entry, &fingerprint).await?;
        output.push(entry);
    }

    let probe = LocalCliProbe::from_config(&config.local_clis);
    for (profile_id, profile_name, provider, bin) in cli_quota_candidates(&config.profiles, &probe) {
        let mut entry = cli_entry(profile_id, profile_name, provider);
        let fingerprint = cli_fingerprint(profile_id, &bin);
        populate_from_cache(pool.as_ref(), &mut entry, &fingerprint).await?;
        if entry.status != "unavailable" || entry.error.is_some() {
            output.push(entry);
        }
    }

    output.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));
    Ok(output)
}

pub(crate) async fn force_refresh_cli_quotas(runtime: &RuntimeState) -> Result<()> {
    sqlx::query("UPDATE subscription_quota_cache SET attempted_at = 0 WHERE profile_id LIKE 'cli:%'")
        .execute(runtime.pool().as_ref())
        .await?;
    let _ = collect_for_runtime(runtime).await?;
    Ok(())
}

pub(crate) async fn collect_for_runtime(runtime: &RuntimeState) -> Result<Vec<SubscriptionMetrics>> {
    let config = runtime.config();
    let credentials_path = runtime.credentials_path();
    let mut credentials = runtime.config_store().load_credentials()?;
    let pool = runtime.pool();
    let mut pending = Vec::new();
    let mut output = Vec::new();
    for profile in &config.profiles {
        if profile.auth_method != AuthMethod::OAuth {
            continue;
        }
        let mut entry = entry_for_profile(profile);
        if non_empty_access_token(&credentials, &profile.id).is_none() {
            sqlx::query("DELETE FROM subscription_quota_cache WHERE profile_id = ?")
                .bind(&profile.id)
                .execute(pool.as_ref())
                .await?;
            output.push(entry);
            continue;
        }
        // A quota request runs no model, so any id fills the provider config's slot.
        let model = config.chat_model_for(&profile.id).unwrap_or("quota");
        match provider_config_from_profile(
            &config,
            &mut credentials,
            credentials_path,
            profile,
            model,
        )
        .await
        {
            // The resolved endpoint is already the official one (or a test mock).
            Ok(resolved) => {
                pending.push((entry, resolved));
            }
            Err(_) => {
                entry.status = "unavailable".into();
                entry.error = Some("Unable to resolve OAuth credentials".into());
                output.push(entry);
            }
        }
    }
    runtime.update_redactor(&credentials);
    let results = stream::iter(pending)
        .map(|(entry, resolved)| refresh(pool.as_ref(), entry, resolved))
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    for result in results {
        output.push(result?);
    }

    let probe = LocalCliProbe::from_config(&config.local_clis);
    let candidates = cli_quota_candidates(&config.profiles, &probe);
    if !candidates.is_empty() {
        let (codex_ready, claude_ready, agy_ready) = check_ready_for_quota(&probe).await;
        let mut cli_pending = Vec::new();
        for (profile_id, profile_name, provider, bin) in candidates {
            let ready = match profile_id {
                "cli:codex" => codex_ready,
                "cli:claude" => claude_ready,
                "cli:antigravity" => agy_ready,
                _ => false,
            };
            if !ready {
                sqlx::query("DELETE FROM subscription_quota_cache WHERE profile_id = ?")
                    .bind(profile_id)
                    .execute(pool.as_ref())
                    .await?;
                continue;
            }
            cli_pending.push((cli_entry(profile_id, profile_name, provider), bin));
        }
        let home = probe.home.clone();
        let cli_results = stream::iter(cli_pending)
            .map(|(entry, bin)| refresh_cli_quota(pool.as_ref(), entry, bin, home.clone()))
            .buffered(3)
            .collect::<Vec<_>>()
            .await;
        for result in cli_results {
            output.push(result?);
        }
    }

    output.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));
    Ok(output)
}

fn cli_quota_candidates(
    profiles: &[ProviderProfile],
    probe: &LocalCliProbe,
) -> Vec<(&'static str, &'static str, &'static str, PathBuf)> {
    let has_openai_oauth = profiles
        .iter()
        .any(|p| p.provider_kind == Provider::OpenAI && p.auth_method == AuthMethod::OAuth);
    let has_anthropic_oauth = profiles
        .iter()
        .any(|p| p.provider_kind == Provider::Anthropic && p.auth_method == AuthMethod::OAuth);

    let mut out = Vec::new();
    if !has_openai_oauth {
        if let Some(bin) = probe.locate_codex() {
            out.push(("cli:codex", "OpenAI Codex", "openai", bin));
        }
    }
    if !has_anthropic_oauth {
        if let Some(bin) = probe.locate_claude() {
            out.push(("cli:claude", "Claude Code", "anthropic", bin));
        }
    }
    if let Some(bin) = probe.locate_antigravity() {
        out.push(("cli:antigravity", "Google Antigravity", "antigravity", bin));
    }
    out
}

fn cli_entry(profile_id: &str, profile_name: &str, provider: &str) -> SubscriptionMetrics {
    SubscriptionMetrics {
        profile_id: profile_id.to_owned(),
        profile_name: profile_name.to_owned(),
        provider: provider.to_owned(),
        plan_type: None,
        status: "disconnected".into(),
        observed_at: None,
        error: None,
        windows: Vec::new(),
        credits: None,
    }
}

fn cli_fingerprint(profile_id: &str, bin: &Path) -> String {
    let bin_str = bin.to_string_lossy();
    sha256_null_delimited(&["cli", profile_id, bin_str.as_ref()])
}

async fn refresh_cli_quota(
    pool: &SqlitePool,
    mut entry: SubscriptionMetrics,
    bin: PathBuf,
    home: PathBuf,
) -> Result<SubscriptionMetrics> {
    let fingerprint = cli_fingerprint(&entry.profile_id, &bin);
    let now = Utc::now().timestamp();
    let claimed = sqlx::query("INSERT INTO subscription_quota_cache (profile_id, fingerprint, attempted_at) VALUES (?, ?, ?) ON CONFLICT(profile_id) DO UPDATE SET fingerprint=excluded.fingerprint, attempted_at=excluded.attempted_at, snapshot=CASE WHEN fingerprint=excluded.fingerprint THEN snapshot ELSE NULL END, observed_at=CASE WHEN fingerprint=excluded.fingerprint THEN observed_at ELSE NULL END, last_error=CASE WHEN fingerprint=excluded.fingerprint THEN last_error ELSE NULL END WHERE fingerprint != excluded.fingerprint OR attempted_at <= ?")
        .bind(&entry.profile_id).bind(&fingerprint).bind(now).bind(now - 60).execute(pool).await?.rows_affected() > 0;
    if claimed {
        let fetched = match entry.profile_id.as_str() {
            "cli:codex" => fetch_codex_quota(&bin, &home).await,
            "cli:claude" => fetch_claude_quota(&bin, &home).await,
            "cli:antigravity" => fetch_antigravity_quota(&bin, &home).await,
            other => Err(AppError::Provider(format!("Unsupported CLI quota target: {other}"))),
        };
        let (snapshot, error) = match fetched {
            Ok(snapshot) => (
                Some(serde_json::to_string(&snapshot).map_err(|_| {
                    AppError::Provider("Unable to cache subscription quota".into())
                })?),
                None,
            ),
            Err(error) => (None, Some(error.to_string())),
        };
        sqlx::query("UPDATE subscription_quota_cache SET snapshot=COALESCE(?, snapshot), observed_at=CASE WHEN ? IS NOT NULL THEN ? ELSE observed_at END, last_error=? WHERE profile_id=? AND fingerprint=? AND attempted_at=?")
            .bind(&snapshot).bind(&snapshot).bind(Utc::now().to_rfc3339()).bind(error).bind(&entry.profile_id).bind(&fingerprint).bind(now).execute(pool).await?;
    }
    populate_from_cache(pool, &mut entry, &fingerprint).await?;
    Ok(entry)
}

async fn refresh(
    pool: &SqlitePool,
    mut entry: SubscriptionMetrics,
    config: ProviderConfig,
) -> Result<SubscriptionMetrics> {
    let (token, endpoint) = match &config {
        ProviderConfig::OpenAI {
            auth: auth @ (OpenAIAuth::Codex { .. } | OpenAIAuth::CodexProfile { .. }),
            base_url,
            ..
        } => (auth.oauth_token().await?, base_url.as_deref().unwrap_or("")),
        ProviderConfig::Anthropic {
            auth: auth @ (AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. }),
            base_url,
            ..
        } => (auth.oauth_token().await?, base_url.as_deref().unwrap_or("")),
        _ => unreachable!(),
    };
    let fingerprint = sha256_null_delimited(&[entry.provider.as_str(), token.as_str(), endpoint]);
    let now = Utc::now().timestamp();
    let claimed = sqlx::query("INSERT INTO subscription_quota_cache (profile_id, fingerprint, attempted_at) VALUES (?, ?, ?) ON CONFLICT(profile_id) DO UPDATE SET fingerprint=excluded.fingerprint, attempted_at=excluded.attempted_at, snapshot=CASE WHEN fingerprint=excluded.fingerprint THEN snapshot ELSE NULL END, observed_at=CASE WHEN fingerprint=excluded.fingerprint THEN observed_at ELSE NULL END, last_error=CASE WHEN fingerprint=excluded.fingerprint THEN last_error ELSE NULL END WHERE fingerprint != excluded.fingerprint OR attempted_at <= ?")
        .bind(&entry.profile_id).bind(&fingerprint).bind(now).bind(now - 60).execute(pool).await?.rows_affected() > 0;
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
            .bind(&snapshot).bind(&snapshot).bind(Utc::now().to_rfc3339()).bind(error).bind(&entry.profile_id).bind(&fingerprint).bind(now).execute(pool).await?;
    }
    populate_from_cache(pool, &mut entry, &fingerprint).await?;
    Ok(entry)
}
