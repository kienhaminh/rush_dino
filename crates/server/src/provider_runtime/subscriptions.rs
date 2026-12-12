use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use futures::{stream, StreamExt};
use rushdino_common::{
    config::{AuthMethod, CredentialsConfig, Provider, ProviderProfile, RemoteMode},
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
    cli_providers::{
        check_ready_for_quota, fetch_antigravity_quota, fetch_claude_quota, fetch_codex_quota,
    },
    local_cli::LocalCliProbe,
    provider_runtime::provider_config_from_profile_with_cache,
    runtime_state::RuntimeState,
    state::AppState,
};

#[derive(Debug, Clone, Serialize)]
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

/// A cached reading older than this is out of date even when no refresh reported an error:
/// refreshes run every [`REFRESH_EVERY`], so a reading this old means they stopped landing.
const STALE_AFTER_SECS: i64 = 10 * 60;

/// What a profile's card says when its sign-in can't give a token for the quota read.
const UNRESOLVED_CREDENTIALS: &str = "Unable to resolve OAuth credentials";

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

struct CachedQuotaRow {
    snapshot: Option<String>,
    observed_at: Option<String>,
    last_error: Option<String>,
}

fn apply_cached_row(
    entry: &mut SubscriptionMetrics,
    row: Option<&CachedQuotaRow>,
    now: DateTime<Utc>,
) {
    entry.status = "unavailable".into();
    if let Some(row) = row {
        entry.error = row.last_error.clone();
        entry.observed_at = row.observed_at.clone();
        if let Some(snapshot) = row
            .snapshot
            .as_deref()
            .and_then(|json| serde_json::from_str::<SubscriptionQuotaSnapshot>(json).ok())
        {
            entry.plan_type = snapshot.plan_type;
            entry.windows = snapshot.windows;
            entry.credits = snapshot.credits;
            entry.status = if entry.error.is_some()
                || observed_too_long_ago(entry.observed_at.as_deref(), now)
            {
                "stale"
            } else {
                "available"
            }
            .into();
        }
    }
}

/// True when a reading's `observed_at` is missing, unreadable, or older than [`STALE_AFTER_SECS`].
fn observed_too_long_ago(observed_at: Option<&str>, now: DateTime<Utc>) -> bool {
    observed_at
        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
        .is_none_or(|at| (now - at.with_timezone(&Utc)).num_seconds() > STALE_AFTER_SECS)
}

/// The cache key of a sign-in profile's reading: its provider, stored access token and endpoint,
/// so a reading never outlives the account it was read for.
fn stored_token_fingerprint(provider: &str, token: &str, profile: &ProviderProfile) -> String {
    let endpoint = profile
        .sign_in_endpoint()
        .ok()
        .flatten()
        .unwrap_or_default();
    sha256_null_delimited(&[provider, token, &endpoint])
}

/// What the card says when a sign-in profile can't give a token. Sign-in failures are written
/// for the user ("…has expired. Sign in again in Settings → Providers."); anything else stays
/// generic so no internal detail reaches the card.
fn credential_error(error: &AppError) -> String {
    match error {
        AppError::ProviderFailed(failure) if !failure.message.trim().is_empty() => {
            failure.message.clone()
        }
        _ => UNRESOLVED_CREDENTIALS.into(),
    }
}

/// Records that a sign-in profile's quota read failed before it reached the provider, so the
/// cached reading `read_cached` serves turns stale and carries the reason instead of passing
/// for current. A reading of another account (another fingerprint) is dropped.
async fn record_failure(
    pool: &SqlitePool,
    mut entry: SubscriptionMetrics,
    fingerprint: &str,
    error: String,
) -> Result<SubscriptionMetrics> {
    sqlx::query("INSERT INTO subscription_quota_cache (profile_id, fingerprint, attempted_at, last_error) VALUES (?, ?, ?, ?) ON CONFLICT(profile_id) DO UPDATE SET fingerprint=excluded.fingerprint, attempted_at=excluded.attempted_at, last_error=excluded.last_error, snapshot=CASE WHEN fingerprint=excluded.fingerprint THEN snapshot ELSE NULL END, observed_at=CASE WHEN fingerprint=excluded.fingerprint THEN observed_at ELSE NULL END")
        .bind(&entry.profile_id)
        .bind(fingerprint)
        .bind(Utc::now().timestamp())
        .bind(error)
        .execute(pool)
        .await?;
    populate_from_cache(pool, &mut entry, fingerprint).await?;
    Ok(entry)
}

async fn load_all_cached_quotas(
    pool: &SqlitePool,
) -> Result<HashMap<(String, String), CachedQuotaRow>> {
    let rows = sqlx::query(
        "SELECT profile_id, fingerprint, snapshot, observed_at, last_error FROM subscription_quota_cache",
    )
    .fetch_all(pool)
    .await?;
    let mut cached = HashMap::with_capacity(rows.len());
    for row in rows {
        let profile_id: String = row.get("profile_id");
        let fingerprint: String = row.get("fingerprint");
        cached.insert(
            (profile_id, fingerprint),
            CachedQuotaRow {
                snapshot: row.try_get("snapshot")?,
                observed_at: row.try_get("observed_at")?,
                last_error: row.try_get("last_error")?,
            },
        );
    }
    Ok(cached)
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
    let cached_row = match row {
        Some(row) => Some(CachedQuotaRow {
            snapshot: row.try_get("snapshot")?,
            observed_at: row.try_get("observed_at")?,
            last_error: row.try_get("last_error")?,
        }),
        None => None,
    };
    apply_cached_row(entry, cached_row.as_ref(), Utc::now());
    Ok(())
}

/// Non-blocking cache read for `GET /api/metrics` and `GET /api/providers/usage`: never performs
/// upstream quota HTTP or OAuth token refresh, while still rejecting stale account snapshots.
pub(crate) async fn read_cached(runtime: &RuntimeState) -> Result<Vec<SubscriptionMetrics>> {
    let config = runtime.config();
    let credentials = runtime.config_store().load_credentials_cached()?;
    let pool = runtime.pool();
    let candidates = if config.remote.mode == RemoteMode::Off {
        let probe = runtime.local_cli_cache().probe(&config.local_clis);
        cli_quota_candidates(&config.profiles, &probe)
    } else {
        Vec::new()
    };
    let has_oauth = config
        .profiles
        .iter()
        .any(|p| p.auth_method == AuthMethod::OAuth);
    let cached_quotas = if has_oauth || !candidates.is_empty() {
        load_all_cached_quotas(pool.as_ref()).await?
    } else {
        HashMap::new()
    };

    let now = Utc::now();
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
        let fingerprint = stored_token_fingerprint(&entry.provider, token, profile);
        let row = cached_quotas.get(&(entry.profile_id.clone(), fingerprint));
        apply_cached_row(&mut entry, row, now);
        output.push(entry);
    }

    for (profile_id, profile_name, provider, bin) in candidates {
        let mut entry = cli_entry(profile_id, profile_name, provider);
        let fingerprint = cli_fingerprint(profile_id, &bin);
        let row = cached_quotas.get(&(entry.profile_id.clone(), fingerprint));
        apply_cached_row(&mut entry, row, now);
        if entry.status != "unavailable" || entry.error.is_some() {
            output.push(entry);
        }
    }

    output.sort_by(|a, b| a.profile_id.cmp(&b.profile_id));
    Ok(output)
}

pub(crate) async fn force_refresh_cli_quotas(runtime: &RuntimeState) -> Result<()> {
    sqlx::query(
        "UPDATE subscription_quota_cache SET attempted_at = 0 WHERE profile_id LIKE 'cli:%'",
    )
    .execute(runtime.pool().as_ref())
    .await?;
    let _ = collect_for_runtime(runtime).await?;
    Ok(())
}

pub(crate) async fn collect_for_runtime(
    runtime: &RuntimeState,
) -> Result<Vec<SubscriptionMetrics>> {
    let config = runtime.config();
    let credentials_path = runtime.credentials_path();
    let credentials = runtime.config_store().load_credentials_cached()?;
    let pool = runtime.pool();
    let mut pending = Vec::new();
    let mut output = Vec::new();
    for profile in &config.profiles {
        if profile.auth_method != AuthMethod::OAuth {
            continue;
        }
        let entry = entry_for_profile(profile);
        let Some(token) = non_empty_access_token(&credentials, &profile.id) else {
            sqlx::query("DELETE FROM subscription_quota_cache WHERE profile_id = ?")
                .bind(&profile.id)
                .execute(pool.as_ref())
                .await?;
            output.push(entry);
            continue;
        };
        let stored_fingerprint = stored_token_fingerprint(&entry.provider, token, profile);
        // A quota request runs no model, so any id fills the provider config's slot.
        let model = config.chat_model_for(&profile.id).unwrap_or("quota");
        match provider_config_from_profile_with_cache(
            &config,
            credentials.as_ref(),
            credentials_path,
            Some(runtime.token_sources()),
            profile,
            model,
        )
        .await
        {
            // The resolved endpoint is already the official one (or a test mock).
            Ok(resolved) => {
                pending.push((entry, resolved, stored_fingerprint));
            }
            // An expired sign-in must not leave the last reading passing for current.
            Err(error) => {
                output.push(
                    record_failure(
                        pool.as_ref(),
                        entry,
                        &stored_fingerprint,
                        credential_error(&error),
                    )
                    .await?,
                );
            }
        }
    }
    runtime.update_redactor(&credentials);
    let results = stream::iter(pending)
        .map(|(entry, resolved, stored_fingerprint)| {
            refresh(pool.as_ref(), entry, resolved, stored_fingerprint)
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    for result in results {
        output.push(result?);
    }

    if config.remote.mode == RemoteMode::Off {
        let probe = runtime.local_cli_cache().probe(&config.local_clis);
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
    }

    runtime.bump_metrics_epoch();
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
            other => Err(AppError::Provider(format!(
                "Unsupported CLI quota target: {other}"
            ))),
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
    stored_fingerprint: String,
) -> Result<SubscriptionMetrics> {
    let (token, endpoint) = match &config {
        ProviderConfig::OpenAI {
            auth: auth @ (OpenAIAuth::Codex { .. } | OpenAIAuth::CodexProfile { .. }),
            base_url,
            ..
        } => (auth.oauth_token().await, base_url.as_deref().unwrap_or("")),
        ProviderConfig::Anthropic {
            auth: auth @ (AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. }),
            base_url,
            ..
        } => (auth.oauth_token().await, base_url.as_deref().unwrap_or("")),
        _ => unreachable!(),
    };
    // One profile's sign-in failing must not stop the other profiles' refresh.
    let token = match token {
        Ok(token) => token,
        Err(error) => {
            return record_failure(pool, entry, &stored_fingerprint, credential_error(&error))
                .await;
        }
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

#[cfg(test)]
#[path = "subscriptions_tests.rs"]
mod tests;
