use serde_json::json;

use crate::models::{ProviderKind, QuotaCredits, QuotaWindow, SubscriptionMetrics};

use super::count_noun;
use super::profile_key_provider;
use super::general::extract_port_from_url;
use super::providers::{
    NewProfileAuth, credential_is_set, oauth_status_label, profile_api_key_set,
    profile_oauth_connected, provider_supports_oauth,
};
use super::usage::{
    QuotaTone, format_credits_summary, format_remaining_percent, format_reset_timestamp,
    is_using_credits_active, quota_bar_tone, quota_window_label,
};

fn make_window(id: &str, label: &str, used_percent: f64, duration_mins: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        id: id.to_owned(),
        label: label.to_owned(),
        used_percent,
        window_duration_mins: duration_mins,
        resets_at: None,
    }
}

fn make_subscription(
    status: &str,
    windows: Vec<QuotaWindow>,
    credits: Option<QuotaCredits>,
) -> SubscriptionMetrics {
    SubscriptionMetrics {
        profile_id: "prof-1".to_owned(),
        profile_name: "Claude Max".to_owned(),
        provider: "anthropic".to_owned(),
        plan_type: Some("Max".to_owned()),
        status: status.to_owned(),
        observed_at: None,
        error: None,
        windows,
        credits,
    }
}

#[test]
fn remaining_percent_formatting_clamps_and_rounds_cleanly() {
    assert_eq!(format_remaining_percent(100.0), "100%");
    assert_eq!(format_remaining_percent(42.5), "42.5%");
    assert_eq!(format_remaining_percent(42.54), "42.5%");
    assert_eq!(format_remaining_percent(0.0), "0%");
    assert_eq!(format_remaining_percent(-12.0), "0%");
    assert_eq!(format_remaining_percent(120.0), "100%");
    assert_eq!(format_remaining_percent(f64::NAN), "0%");
}

#[test]
fn quota_window_labels_map_standard_windows() {
    assert_eq!(quota_window_label("5-hour"), "Current session");
    assert_eq!(quota_window_label("7-day"), "Weekly");
    assert_eq!(quota_window_label("Codex 7-day"), "Weekly usage");
    assert_eq!(quota_window_label("Custom"), "Custom");
}

#[test]
fn credits_label_formats_unlimited_usd_credit_count_and_unavailable() {
    let none = format_credits_summary(None);
    assert_eq!(none.label, "Credits");
    assert_eq!(none.value, "Unavailable");
    assert!(!none.available);

    let unlimited = format_credits_summary(Some(&QuotaCredits {
        has_credits: true,
        unlimited: true,
        balance: None,
        used: None,
        limit: None,
        unit: None,
    }));
    assert_eq!(unlimited.label, "Credits");
    assert_eq!(unlimited.value, "Unlimited");
    assert!(unlimited.available);

    let usd_balance = format_credits_summary(Some(&QuotaCredits {
        has_credits: true,
        unlimited: false,
        balance: Some(18.5),
        used: None,
        limit: None,
        unit: Some("usd".to_owned()),
    }));
    assert_eq!(usd_balance.label, "Credits");
    assert_eq!(usd_balance.value, "$18.50");
    assert!(usd_balance.available);

    let extra_usage = format_credits_summary(Some(&QuotaCredits {
        has_credits: true,
        unlimited: false,
        balance: Some(12.25),
        used: Some(7.75),
        limit: Some(20.0),
        unit: Some("usd".to_owned()),
    }));
    assert_eq!(extra_usage.label, "Extra usage");
    assert_eq!(extra_usage.value, "$7.75 / $20.00");
    assert!(extra_usage.available);

    let generic_credits = format_credits_summary(Some(&QuotaCredits {
        has_credits: true,
        unlimited: false,
        balance: Some(150.0),
        used: None,
        limit: None,
        unit: None,
    }));
    assert_eq!(generic_credits.label, "Credits");
    assert_eq!(generic_credits.value, "150 credits");
    assert!(generic_credits.available);
}

#[test]
fn using_credits_highlight_and_bar_tone_follow_rushdino_rules() {
    let five_hour = make_window("anthropic.five_hour", "5-hour", 30.0, Some(300));
    let weekly_exhausted = make_window("anthropic.seven_day", "7-day", 100.0, Some(10080));

    let sub_using_credits = make_subscription(
        "available",
        vec![five_hour.clone(), weekly_exhausted.clone()],
        Some(QuotaCredits {
            has_credits: true,
            unlimited: false,
            balance: Some(12.40),
            used: None,
            limit: None,
            unit: Some("usd".to_owned()),
        }),
    );
    assert!(is_using_credits_active(&sub_using_credits));
    assert_eq!(quota_bar_tone(&five_hour, true), QuotaTone::Normal);
    assert_eq!(quota_bar_tone(&weekly_exhausted, true), QuotaTone::Attention);

    let sub_exhausted_no_credits = make_subscription(
        "available",
        vec![five_hour.clone(), weekly_exhausted.clone()],
        Some(QuotaCredits {
            has_credits: false,
            unlimited: false,
            balance: Some(0.0),
            used: None,
            limit: None,
            unit: Some("usd".to_owned()),
        }),
    );
    assert!(!is_using_credits_active(&sub_exhausted_no_credits));
    assert_eq!(quota_bar_tone(&weekly_exhausted, false), QuotaTone::Danger);

    let sub_weekly_ok = make_subscription(
        "available",
        vec![make_window("anthropic.seven_day", "7-day", 60.0, Some(10080))],
        Some(QuotaCredits {
            has_credits: true,
            unlimited: true,
            balance: None,
            used: None,
            limit: None,
            unit: None,
        }),
    );
    assert!(!is_using_credits_active(&sub_weekly_ok));
}

#[test]
fn reset_timestamp_and_credential_helpers_handle_valid_and_empty_inputs() {
    assert!(format_reset_timestamp(None).is_none());
    assert!(format_reset_timestamp(Some("   ")).is_none());
    let formatted = format_reset_timestamp(Some("2026-11-30T15:00:00Z")).expect("formatted");
    assert!(formatted.starts_with("Resets "));

    let creds = json!({
        "tinyfish_api_key": "***",
        "gemini_api_key": null,
        "profiles": {
            "p-oauth": { "access_token": "***" },
            "p-or": { "api_key": "***" }
        }
    });
    assert!(credential_is_set(Some(&creds), "tinyfish_api_key"));
    assert!(!credential_is_set(Some(&creds), "gemini_api_key"));
    assert!(profile_oauth_connected(Some(&creds), "p-oauth"));
    assert!(!profile_oauth_connected(Some(&creds), "p-or"));
    assert!(profile_api_key_set(Some(&creds), "p-or"));
    assert_eq!(
        NewProfileAuth::for_kind(ProviderKind::Anthropic),
        NewProfileAuth::OAuth
    );
    assert_eq!(
        NewProfileAuth::for_kind(ProviderKind::Vercel),
        NewProfileAuth::ApiKey
    );

    assert_eq!(
        extract_port_from_url("http://127.0.0.1:28847"),
        Some(28847)
    );
    assert_eq!(extract_port_from_url("http://localhost"), None);

    assert!(provider_supports_oauth(ProviderKind::OpenAI));
    assert!(provider_supports_oauth(ProviderKind::Anthropic));
    assert!(!provider_supports_oauth(ProviderKind::OpenRouter));
}

#[test]
fn counts_and_oauth_statuses_read_as_plain_copy() {
    assert_eq!(count_noun(1, "profile", "profiles"), "1 profile");
    assert_eq!(count_noun(0, "plan", "plans"), "0 plans");
    assert_eq!(count_noun(3, "plan", "plans"), "3 plans");

    assert_eq!(oauth_status_label("waiting"), "Waiting for sign-in");
    assert_eq!(oauth_status_label("connected"), "Signed in");
    assert_eq!(oauth_status_label("failed"), "Sign-in failed");
    assert_eq!(oauth_status_label("expired"), "Sign-in expired");
    assert_eq!(oauth_status_label("something_new"), "Checking status");
}

// Failure case: a model key row writes to top-level credentials instead of its provider's
// profile, or a tool key is mistaken for a model key.
#[test]
fn model_key_rows_save_on_their_providers_profile() {
    assert_eq!(
        profile_key_provider("openrouter_api_key"),
        Some(("openrouter", "OpenRouter"))
    );
    assert_eq!(
        profile_key_provider("vercel_api_key"),
        Some(("vercel", "Vercel"))
    );
    for tool_key in ["tinyfish_api_key", "typesafe_api_key"] {
        assert_eq!(profile_key_provider(tool_key), None, "{tool_key}");
    }
}
