use chrono::{DateTime, Utc};
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError,
};

use super::{apply_cached_row, credential_error, CachedQuotaRow, SubscriptionMetrics};

const SNAPSHOT: &str = r#"{"planType":"max","windows":[{"id":"anthropic.seven_day","label":"7-day","usedPercent":83.0,"windowDurationMins":10080,"resetsAt":"2026-12-03T19:00:00Z"}]}"#;

fn entry() -> SubscriptionMetrics {
    SubscriptionMetrics {
        profile_id: "claude".into(),
        profile_name: "Claude Code".into(),
        provider: "anthropic".into(),
        plan_type: None,
        status: "disconnected".into(),
        observed_at: None,
        error: None,
        windows: Vec::new(),
        credits: None,
    }
}

fn row(observed_at: &str, last_error: Option<&str>) -> CachedQuotaRow {
    CachedQuotaRow {
        snapshot: Some(SNAPSHOT.into()),
        observed_at: Some(observed_at.into()),
        last_error: last_error.map(str::to_owned),
    }
}

fn at(rfc3339: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(rfc3339)
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn apply_cached_row_classifies_fresh_and_stale_readings() {
    for (label, observed_at, error, expected_status, expected_error, expected_pct) in [
        (
            "recent without error",
            Some("2026-12-10T07:20:00+00:00"),
            None,
            "available",
            None,
            Some(83.0),
        ),
        (
            "old without error",
            Some("2026-12-02T10:22:18+00:00"),
            None,
            "stale",
            None,
            Some(83.0),
        ),
        (
            "failed refresh",
            Some("2026-12-10T07:20:00+00:00"),
            Some("rate limited"),
            "stale",
            Some("rate limited"),
            Some(83.0),
        ),
        (
            "unparseable timestamp",
            Some("not a time"),
            None,
            "stale",
            None,
            Some(83.0),
        ),
        ("missing timestamp", None, None, "stale", None, Some(83.0)),
    ] {
        let mut entry = entry();
        let mut cached = row(observed_at.unwrap_or("2026-12-10T07:20:00+00:00"), error);
        if observed_at.is_none() {
            cached.observed_at = None;
        }
        apply_cached_row(&mut entry, Some(&cached), at("2026-12-10T07:21:00Z"));
        assert_eq!(entry.status, expected_status, "{label}");
        assert_eq!(entry.error.as_deref(), expected_error, "{label}");
        assert_eq!(
            entry.windows.first().map(|w| w.used_percent),
            expected_pct,
            "{label}"
        );
    }
}

#[test]
fn credential_errors_show_sign_in_advice_and_hide_internal_detail() {
    let expired = AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(401),
        message:
            "the sign-in for 'Claude Code' has expired. Sign in again in Settings → Providers."
                .into(),
    });
    assert_eq!(
        credential_error(&expired),
        "the sign-in for 'Claude Code' has expired. Sign in again in Settings → Providers."
    );
    let internal = AppError::Agent("configuration lock failed: /secret/path".into());
    assert_eq!(
        credential_error(&internal),
        "Unable to resolve OAuth credentials"
    );
}

#[test]
fn quota_falls_back_to_local_clis_and_respects_explicit_server_choices() {
    use rushdino_common::{
        config::{
            AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile, RemoteMode,
        },
        AppConfig, CredentialsConfig,
    };

    let home = tempfile::tempdir().unwrap();
    for name in ["codex", "claude", "agy"] {
        let bin = home.path().join(name);
        std::fs::write(&bin, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let mut config = AppConfig::default();
    config.local_clis.discover_system_paths = false;
    config.local_clis.bin_dirs = vec![home.path().to_owned()];
    config.profiles.push(ProviderProfile {
        id: "work".into(),
        name: "Work".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: None,
    });
    let mut credentials = CredentialsConfig::default();
    let ids = |config: &AppConfig, credentials: &CredentialsConfig| {
        super::cli_quota_candidates(config, credentials)
            .into_iter()
            .map(|(entry, _, _)| entry.profile_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(&config, &credentials),
        ["cli:codex", "cli:claude", "cli:antigravity"]
    );
    credentials.profiles.insert(
        "work".into(),
        ProfileSecrets {
            access_token: Some("fixture".into()),
            ..Default::default()
        },
    );
    assert_eq!(
        ids(&config, &credentials),
        ["cli:claude", "cli:antigravity"]
    );
    config.remote.mode = RemoteMode::Edge;
    assert!(ids(&config, &credentials).is_empty());
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "cli:codex".into(),
        model: "fixture".into(),
    });
    assert_eq!(ids(&config, &credentials), ["cli:codex"]);
}
