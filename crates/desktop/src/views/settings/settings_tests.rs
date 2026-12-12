use serde_json::json;

use crate::models::{
    CliModelEntry, CliProviderStatus, HealthResponse, QuotaCredits, QuotaWindow,
    SubscriptionMetrics,
};
use crate::state::ServerStatus;

use super::components::DotTone;
use super::count_noun;
use super::general::{connection_line, network_label};
use super::profile_key_provider;
use super::providers::{
    chat_blocker_copy, cli_provider_status_copy, credential_is_set, oauth_status_label,
    profile_api_key_set,
};
use super::should_reload_on_settings_observe;
use super::subscription_oauth::subscription_row_state;
use super::usage::{
    QuotaTone, awaiting_usage, format_credits_summary, format_remaining_percent,
    format_remaining_whole, format_reset_relative, format_reset_timestamp, group_quota_windows,
    is_using_credits_active, quota_bar_tone, quota_window_label, remaining_credit_label,
};

fn make_window(
    id: &str,
    label: &str,
    used_percent: f64,
    duration_mins: Option<i64>,
) -> QuotaWindow {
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
fn new_sign_in_waits_for_usage_without_masking_errors_or_disconnection() {
    let mut sub = make_subscription("unavailable", vec![], None);
    assert!(awaiting_usage(&sub));
    sub.error = Some("Quota lookup failed".into());
    assert!(!awaiting_usage(&sub));
    for status in ["disconnected", "available", "stale"] {
        assert!(!awaiting_usage(&make_subscription(status, vec![], None)));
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
fn rail_credit_label_shows_reported_balance_independently_of_usage() {
    let mut credits = QuotaCredits {
        has_credits: true,
        unlimited: false,
        balance: Some(52_851.69),
        used: None,
        limit: None,
        unit: Some("credits".to_owned()),
    };
    assert_eq!(
        remaining_credit_label(&credits).as_deref(),
        Some("52,851.69 left")
    );
    credits.balance = Some(0.0);
    assert_eq!(remaining_credit_label(&credits).as_deref(), Some("0 left"));
    credits.unit = Some("usd".to_owned());
    credits.used = Some(7.75);
    credits.limit = Some(20.0);
    credits.balance = Some(12.25);
    assert_eq!(
        remaining_credit_label(&credits).as_deref(),
        Some("$12.25 left")
    );
    credits.balance = Some(f64::NAN);
    assert_eq!(remaining_credit_label(&credits), None);
    credits.balance = None;
    assert_eq!(remaining_credit_label(&credits), None);
    credits.unlimited = true;
    assert_eq!(
        remaining_credit_label(&credits).as_deref(),
        Some("Unlimited")
    );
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
    assert_eq!(
        quota_bar_tone(&weekly_exhausted, true),
        QuotaTone::Attention
    );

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
        vec![make_window(
            "anthropic.seven_day",
            "7-day",
            60.0,
            Some(10080),
        )],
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
    assert!(profile_api_key_set(Some(&creds), "p-or"));
    assert!(!profile_api_key_set(Some(&creds), "p-oauth"));
}

#[test]
fn connection_line_says_where_and_whether_chat_works() {
    let health: HealthResponse = serde_json::from_value(json!({ "status": "ok" })).unwrap();
    let ready = ServerStatus::Ready(health);
    let (tone, label, detail) = connection_line(&ready, Some("This Mac"), Some(true));
    assert_eq!((tone, label), (DotTone::Ok, "Connected"));
    assert_eq!(detail.as_deref(), Some("This Mac · Chat ready"));

    let (_, _, detail) = connection_line(&ready, Some("Railway"), Some(false));
    assert_eq!(detail.as_deref(), Some("Railway · Chat needs a model"));

    let error = ServerStatus::Error("connection refused".to_owned());
    let (tone, label, detail) = connection_line(&error, Some("Railway"), Some(true));
    assert_eq!((tone, label), (DotTone::Bad, "Can't connect"));
    assert_eq!(detail.as_deref(), Some("Railway · connection refused"));

    let (tone, label, detail) = connection_line(&ServerStatus::Unconfigured, None, None);
    assert_eq!((tone, label), (DotTone::Idle, "Not connected"));
    assert_eq!(detail, None);
}

#[test]
fn cli_provider_status_copy_covers_all_auth_states() {
    let base = |id: &str, binary: &str, auth_state: &str, login_command: &str| CliProviderStatus {
        id: id.to_owned(),
        name: id.to_owned(),
        binary: binary.to_owned(),
        installed: auth_state != "not_installed",
        path: Some(format!("/usr/local/bin/{binary}")),
        version: Some("1.0.0".to_owned()),
        auth_state: auth_state.to_owned(),
        auth_method: None,
        account: Some("op@example.com".to_owned()),
        plan: Some("Max (5x)".to_owned()),
        login_command: login_command.to_owned(),
        note: None,
        models: vec![CliModelEntry {
            id: "m1".to_owned(),
            label: None,
        }],
        observed_at: "2026-12-03T06:00:00Z".to_owned(),
    };

    let claude = base("claude", "claude", "ready", "claude auth login");
    let (tone, label, detail) = cli_provider_status_copy(&claude, false, false);
    assert!(matches!(tone, DotTone::Ok));
    assert_eq!(label, "Connected");
    assert_eq!(detail.as_deref(), Some("Max (5x)"));
    // The CLI's version is a Developer mode detail.
    let (_, _, detail) = cli_provider_status_copy(&claude, false, true);
    assert_eq!(detail.as_deref(), Some("Max (5x) · 1.0.0"));

    let opencode = base("opencode", "opencode", "needs_login", "opencode auth login");
    let (tone, label, detail) = cli_provider_status_copy(&opencode, false, false);
    assert!(matches!(tone, DotTone::Live));
    assert_eq!(label, "Sign in required");
    assert_eq!(
        detail.as_deref(),
        Some("Run `opencode auth login` in your terminal")
    );

    let (tone, label, detail) = cli_provider_status_copy(
        &base("codex", "codex", "not_installed", "codex login"),
        false,
        false,
    );
    assert!(matches!(tone, DotTone::Idle));
    assert_eq!(label, "Not installed");
    assert_eq!(detail.as_deref(), Some("codex not found on PATH"));

    // On a server elsewhere the terminal is the server's, and Codex and Claude Code sign in
    // through the row's button instead.
    let (_, _, detail) = cli_provider_status_copy(&opencode, true, false);
    assert_eq!(
        detail.as_deref(),
        Some("Run `opencode auth login` in a terminal on the server")
    );
    let (_, label, detail) = cli_provider_status_copy(
        &base("codex", "codex", "needs_login", "codex login"),
        true,
        false,
    );
    assert_eq!((label, detail), ("Sign in required", None));
    let (_, _, detail) = cli_provider_status_copy(
        &base("codex", "codex", "not_installed", "codex login"),
        true,
        false,
    );
    assert_eq!(detail.as_deref(), Some("codex is not on the server"));

    let mut failed = base("antigravity", "agy", "unknown", "agy");
    failed.note = Some("CLI timed out".to_owned());
    let (tone, label, detail) = cli_provider_status_copy(&failed, false, false);
    assert!(matches!(tone, DotTone::Bad));
    assert_eq!(label, "Check failed");
    assert_eq!(detail.as_deref(), Some("CLI timed out"));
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

#[test]
fn family_quota_windows_group_under_one_heading() {
    let windows = vec![
        make_window("agy.g5", "Gemini · 5-hour", 23.5, Some(300)),
        make_window("agy.gw", "Gemini · Weekly", 57.5, Some(10080)),
        make_window("agy.c5", "Claude & GPT · 5-hour", 0.0, Some(300)),
    ];
    let groups = group_quota_windows(&windows);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].name, Some("Gemini"));
    let labels: Vec<&str> = groups[0].windows.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(labels, ["Current session", "Weekly"]);
    assert_eq!(groups[1].name, Some("Claude & GPT"));
    assert!(
        groups
            .iter()
            .flat_map(|g| &g.windows)
            .all(|(l, _)| !l.contains('·'))
    );

    let plain = vec![make_window(
        "anthropic.five_hour",
        "5-hour",
        10.0,
        Some(300),
    )];
    let groups = group_quota_windows(&plain);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, None);
    assert_eq!(groups[0].windows[0].0, "Current session");
}

#[test]
fn compact_remaining_is_whole_without_hiding_a_sliver_or_a_used_window() {
    assert_eq!(format_remaining_whole(76.5), "77%");
    assert_eq!(format_remaining_whole(100.0), "100%");
    assert_eq!(format_remaining_whole(99.8), "99%");
    assert_eq!(format_remaining_whole(0.3), "1%");
    assert_eq!(format_remaining_whole(0.0), "0%");
    assert_eq!(format_remaining_whole(f64::NAN), "0%");
}

#[test]
fn reset_reads_as_time_today_weekday_this_week_and_date_beyond() {
    use chrono::{Duration, Local, TimeZone};
    let now = Local.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap();
    let at = |d: Duration| (now + d).to_rfc3339();
    assert_eq!(
        format_reset_relative(Some(&at(Duration::hours(11))), now).unwrap(),
        "Resets 20:00"
    );
    let in_five_days = now + Duration::days(5);
    assert_eq!(
        format_reset_relative(Some(&at(Duration::days(5))), now).unwrap(),
        format!("Resets {}", in_five_days.format("%a 09:00"))
    );
    assert_eq!(
        format_reset_relative(Some(&at(Duration::days(9))), now).unwrap(),
        "Resets Dec 12"
    );
    assert_eq!(
        format_reset_relative(Some("soon"), now).unwrap(),
        "Resets soon"
    );
}

#[test]
fn providers_refreshes_once_per_visit_and_on_server_switch() {
    use super::entered_providers;
    use crate::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
    let mut visit = None;
    let mut state = AppState::new_idle();
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Providers;
    assert!(!entered_providers(&mut visit, &state));
    state.api = Some(
        crate::client::ApiClient::new("http://127.0.0.1:28847", "0011223344556677")
            .unwrap()
            .into(),
    );
    assert!(!entered_providers(&mut visit, &state));
    state.server_status =
        ServerStatus::Ready(serde_json::from_value(json!({"status": "ok"})).unwrap());
    assert!(entered_providers(&mut visit, &state));
    assert!(!entered_providers(&mut visit, &state));
    state.connection_generation += 1;
    assert!(entered_providers(&mut visit, &state));
    state.active_settings_section = SettingsSectionKind::General;
    assert!(!entered_providers(&mut visit, &state));
    state.active_settings_section = SettingsSectionKind::Providers;
    assert!(entered_providers(&mut visit, &state));
    state.active_section = NavSection::Chat;
    assert!(!entered_providers(&mut visit, &state));
    state.active_section = NavSection::Settings;
    assert!(entered_providers(&mut visit, &state));
}

#[test]
fn settings_observe_reloads_on_entry_and_generation_change_without_spam() {
    // Initial open when API is ready triggers reload.
    assert!(should_reload_on_settings_observe(
        true, true, false, None, 1, false,
    ));

    // Staying open does NOT re-trigger on unrelated AppState notifications.
    assert!(!should_reload_on_settings_observe(
        true,
        true,
        true,
        Some(1),
        1,
        false,
    ));

    // Leaving and re-entering triggers a fresh reload for the same connection generation.
    assert!(should_reload_on_settings_observe(
        true,
        true,
        false,
        Some(1),
        1,
        false,
    ));

    // Connection generation change resets loaded_for_generation to None and reloads even if already open.
    assert!(should_reload_on_settings_observe(
        true, true, true, None, 2, false,
    ));
    assert!(should_reload_on_settings_observe(
        true,
        true,
        true,
        Some(1),
        2,
        false,
    ));

    // In-flight loading suppresses duplicate reloads on re-entry or generation change.
    assert!(!should_reload_on_settings_observe(
        true,
        true,
        false,
        Some(1),
        1,
        true,
    ));
    assert!(!should_reload_on_settings_observe(
        true, true, true, None, 2, true,
    ));

    // Not on settings or API not ready suppresses reload.
    assert!(!should_reload_on_settings_observe(
        false, true, false, None, 1, false,
    ));
    assert!(!should_reload_on_settings_observe(
        true, false, false, None, 1, false,
    ));
}

#[test]
fn a_remote_server_says_how_it_is_reached_and_where_it_runs() {
    assert_eq!(
        network_label(Some("https://rushdino.tail1234.ts.net"), false),
        "Tailscale"
    );
    assert_eq!(
        network_label(Some("https://rushdino.tail1234.ts.net:8443/"), false),
        "Tailscale"
    );
    assert_eq!(
        network_label(Some("https://203.0.113.7:28843"), true),
        "HTTPS, pinned certificate"
    );
    assert_eq!(
        network_label(Some("https://rushdino.up.railway.app"), false),
        "HTTPS"
    );
    assert_eq!(
        network_label(Some("https://evil.ts.net.example.com"), false),
        "HTTPS"
    );
    assert_eq!(network_label(None, false), "HTTPS");

    let host: crate::models::chat::ServerHost = serde_json::from_value(json!({
        "name": "rushdino-test",
        "os": "linux",
        "arch": "x86_64",
        "version": "0.2.0",
        "platform": "Railway",
    }))
    .unwrap();
    assert_eq!(host.describe(), "rushdino-test · Linux x86_64 · Railway");
}

#[test]
fn a_code_made_here_carries_an_address_another_computer_can_use() {
    use super::devices::code_address;
    let pin = "WNKUWbITCi4VElLUCLlebaxCTFZAYuuRHMdkQMuSbKA";
    let made = json!({ "token": "t", "url": "https://203.0.113.7:28843", "certSha256": pin });
    // Connected on the server's own computer: the server's remote port, with its pin.
    assert_eq!(
        code_address("http://127.0.0.1:28847", &made),
        (
            Some("https://203.0.113.7:28843".to_owned()),
            Some(pin.to_owned())
        )
    );
    // Connected from elsewhere: the address this desktop uses.
    assert_eq!(
        code_address("https://rushdino.tail1234.ts.net", &made),
        (Some("https://rushdino.tail1234.ts.net".to_owned()), None)
    );
    // No remote port: the other desktop asks for the address.
    assert_eq!(
        code_address("http://127.0.0.1:28847", &json!({ "token": "t" })),
        (None, None)
    );
}

#[test]
fn chat_blocker_reads_the_usual_reason_in_plain_words() {
    let plain = "Chat needs a model. Sign in to ChatGPT or Claude, or add an OpenRouter key.";
    assert_eq!(chat_blocker_copy(None), plain);
    assert_eq!(
        chat_blocker_copy(Some(
            "Connect your ChatGPT or Claude subscription in Settings → Providers to enable chat on this server."
        )),
        plain
    );
    assert_eq!(
        chat_blocker_copy(Some("model gpt-x is not available")),
        "Chat can't start: model gpt-x is not available"
    );
}

#[test]
fn subscription_rows_say_whether_the_server_is_signed_in() {
    let plan = |provider: &str, status: &str| SubscriptionMetrics {
        profile_id: format!("{provider}-{status}"),
        profile_name: provider.to_owned(),
        provider: provider.to_owned(),
        plan_type: None,
        status: status.to_owned(),
        observed_at: None,
        error: None,
        windows: Vec::new(),
        credits: None,
    };
    assert_eq!(subscription_row_state(&[], "openai"), None);

    let subs = [
        plan("openai", "available"),
        plan("anthropic", "disconnected"),
    ];
    assert_eq!(
        subscription_row_state(&subs, "openai"),
        Some((DotTone::Ok, "Signed in"))
    );
    assert_eq!(
        subscription_row_state(&subs, "anthropic"),
        Some((DotTone::Live, "Sign in required"))
    );

    // One working plan is enough, even beside one that lost its sign-in.
    let subs = [
        plan("anthropic", "disconnected"),
        plan("anthropic", "stale"),
    ];
    assert_eq!(
        subscription_row_state(&subs, "anthropic"),
        Some((DotTone::Ok, "Signed in"))
    );
}
