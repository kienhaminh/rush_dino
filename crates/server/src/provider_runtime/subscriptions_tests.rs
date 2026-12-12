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
fn a_recent_reading_without_error_is_available() {
    let mut entry = entry();
    apply_cached_row(
        &mut entry,
        Some(&row("2026-12-10T07:20:00+00:00", None)),
        at("2026-12-10T07:21:00Z"),
    );
    assert_eq!(entry.status, "available");
    assert_eq!(entry.windows.len(), 1);
}

#[test]
fn a_reading_that_stopped_refreshing_is_stale_even_without_error() {
    let mut entry = entry();
    apply_cached_row(
        &mut entry,
        Some(&row("2026-12-02T10:22:18+00:00", None)),
        at("2026-12-10T07:20:00Z"),
    );
    assert_eq!(entry.status, "stale");
    assert_eq!(entry.error, None);
    assert_eq!(
        entry.windows[0].used_percent, 83.0,
        "the last reading stays visible, marked out of date"
    );
}

#[test]
fn a_reading_with_a_failed_refresh_is_stale_with_the_reason() {
    let mut entry = entry();
    apply_cached_row(
        &mut entry,
        Some(&row("2026-12-10T07:20:00+00:00", Some("rate limited"))),
        at("2026-12-10T07:21:00Z"),
    );
    assert_eq!(entry.status, "stale");
    assert_eq!(entry.error.as_deref(), Some("rate limited"));
}

#[test]
fn a_reading_of_unknown_age_is_stale() {
    let mut entry = entry();
    let mut cached = row("not a time", None);
    apply_cached_row(&mut entry, Some(&cached), at("2026-12-10T07:21:00Z"));
    assert_eq!(entry.status, "stale");
    cached.observed_at = None;
    apply_cached_row(&mut entry, Some(&cached), at("2026-12-10T07:21:00Z"));
    assert_eq!(entry.status, "stale");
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
