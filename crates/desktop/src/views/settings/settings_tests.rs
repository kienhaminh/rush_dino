use serde_json::json;

use crate::models::{
    CliModelEntry, CliProviderStatus, HealthResponse, QuotaCredits, QuotaWindow,
    SubscriptionMetrics,
};
use crate::state::ServerStatus;

use super::components::DotTone;
use super::count_noun;
use super::profile_key_provider;
use super::providers::{
    Account, PROVIDERS, account_status, accounts, chat_blocker_copy, credential_is_set,
    oauth_status_label, profile_api_key_set,
};
use super::server::{connection_line, network_label};
use super::should_reload_on_settings_observe;
use super::usage::{
    QuotaTone, awaiting_usage, format_credits_summary, format_remaining_percent,
    format_remaining_whole, format_reset_relative, format_reset_timestamp, group_quota_windows,
    headline_window, is_using_credits_active, plan_label, quota_bar_tone, quota_window_label,
    remaining_credit_label,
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
fn connection_line_says_whether_the_server_answers_and_can_chat() {
    let health: HealthResponse = serde_json::from_value(json!({ "status": "ok" })).unwrap();
    let ready = ServerStatus::Ready(health);
    let (tone, label, detail) = connection_line(&ready, Some(true));
    assert_eq!((tone, label), (DotTone::Ok, "Connected"));
    assert_eq!(detail.as_deref(), Some("Chat ready"));

    let (_, _, detail) = connection_line(&ready, Some(false));
    assert_eq!(detail.as_deref(), Some("Chat needs a model"));

    let error = ServerStatus::Error("connection refused".to_owned());
    let (tone, label, detail) = connection_line(&error, Some(true));
    assert_eq!((tone, label), (DotTone::Bad, "Can't connect"));
    assert_eq!(detail.as_deref(), Some("connection refused"));

    let (tone, label, detail) = connection_line(&ServerStatus::Unconfigured, None);
    assert_eq!((tone, label), (DotTone::Idle, "Not connected"));
    assert_eq!(detail, None);
}

fn cli(id: &str, auth_state: &str, plan: Option<&str>) -> CliProviderStatus {
    CliProviderStatus {
        id: id.to_owned(),
        name: format!("{id} CLI"),
        binary: id.to_owned(),
        installed: auth_state != "not_installed",
        path: Some(format!("/usr/local/bin/{id}")),
        version: Some("1.0.0".to_owned()),
        auth_state: auth_state.to_owned(),
        auth_method: None,
        account: Some("op@example.com".to_owned()),
        plan: plan.map(str::to_owned),
        login_command: format!("{id} login"),
        install_command: None,
        install_guide: None,
        sign_in_from_app: false,
        note: None,
        models: vec![CliModelEntry {
            id: "m1".to_owned(),
            label: None,
        }],
        observed_at: "2026-12-03T06:00:00Z".to_owned(),
    }
}

fn plan(profile_id: &str, provider: &str, status: &str) -> SubscriptionMetrics {
    SubscriptionMetrics {
        profile_id: profile_id.to_owned(),
        profile_name: format!("{provider} plan"),
        provider: provider.to_owned(),
        plan_type: Some("prolite".to_owned()),
        status: status.to_owned(),
        observed_at: Some("2026-12-03T06:00:00Z".to_owned()),
        error: None,
        windows: Vec::new(),
        credits: None,
    }
}

// Failure case: a coding CLI is folded into the subscription of the same provider (Codex into
// ChatGPT, Claude Code into Claude), so a CLI found on the machine reads as an account RushDino
// signed in to.
#[test]
fn subscriptions_and_clis_stay_apart() {
    let subs = [
        plan("cli:antigravity", "antigravity", "available"),
        plan("codex-oauth", "openai", "available"),
    ];
    let clis = [
        cli("codex", "ready", None),
        cli("antigravity", "ready", None),
        cli("opencode", "needs_login", None),
        cli("claude", "not_installed", None),
    ];
    let rows = accounts(&subs, &clis, &["openrouter_api_key"]);
    let names =
        |rows: &[Account]| -> Vec<String> { rows.iter().map(|row| row.name.clone()).collect() };
    // Only the sign-in RushDino holds is a subscription, named for the account.
    assert_eq!(
        names(&rows.subscriptions),
        ["ChatGPT subscription, openai plan"]
    );
    assert!(rows.subscriptions[0].cli.is_none());
    // Every supported CLI is its own row under its own name, with only its own reading,
    // installed or not.
    assert_eq!(
        names(&rows.clis),
        ["codex CLI", "antigravity CLI", "opencode CLI", "claude CLI"]
    );
    assert!(
        rows.clis[0].sub.is_none(),
        "Codex never takes ChatGPT's usage"
    );
    assert_eq!(
        rows.clis[1].sub.map(|s| s.profile_id.as_str()),
        Some("cli:antigravity")
    );
    assert_eq!(names(&rows.keys), ["OpenRouter"]);

    // A CLI's reading whose CLI was not listed (the server's own) is still a CLI.
    let subs = [plan("cli:codex", "openai", "available")];
    let rows = accounts(&subs, &[], &[]);
    assert!(rows.subscriptions.is_empty());
    assert_eq!(rows.clis[0].key, "cli:codex");
    assert_eq!(rows.clis[0].logo, "codex");
}

#[test]
fn paired_clis_never_replace_direct_sign_in_or_borrow_a_profiles_usage() {
    let mut subs = [
        plan("cli:codex", "openai", "available"),
        plan("a", "anthropic", "available"),
        plan("b", "anthropic", "disconnected"),
        plan("cli:claude", "anthropic", "available"),
    ];
    subs[1].profile_name = "Work".into();
    subs[2].profile_name = "Personal".into();
    let clis = [
        cli("opencode", "needs_login", None),
        cli("claude", "ready", None),
    ];
    let mut list = accounts(&subs, &clis, &["openrouter_api_key"]);
    let openai = list.take_provider(PROVIDERS[0]);
    assert_eq!(openai.len(), 1);
    assert_eq!(openai[0].name, "Codex CLI");
    assert!(openai[0].subscription().is_none());
    let anthropic = list.take_provider(PROVIDERS[1]);
    assert_eq!(anthropic.len(), 3);
    assert_eq!(anthropic[0].name, "Claude subscription, Work");
    assert_eq!(anthropic[1].name, "Claude subscription, Personal");
    assert_eq!(anthropic[1].subscription().unwrap().profile_id, "b");
    assert_eq!(anthropic[2].name, "Claude Code CLI");
    assert_eq!(anthropic[2].sub.unwrap().profile_id, "cli:claude");
    assert_eq!(list.clis.len(), 1);
    assert_eq!(list.clis[0].key, "cli:opencode");
    assert_eq!(list.keys[0].name, "OpenRouter");
}

#[test]
fn a_row_says_it_is_ready_with_its_plan_or_what_it_needs() {
    let subs = [plan("cli:claude", "anthropic", "available")];
    let clis = [cli("claude", "ready", Some("Max (5x)"))];
    let rows = accounts(&subs, &clis, &[]);
    // The CLI's own plan name reads better than the plan's code.
    assert_eq!(
        account_status(&rows.clis[0], false, false),
        (DotTone::Ok, "Ready", Some("Max (5x)".to_owned()))
    );
    // The CLI's version is a Developer mode detail.
    assert_eq!(
        account_status(&rows.clis[0], true, false).2.as_deref(),
        Some("Max (5x), 1.0.0")
    );

    let subs = [plan("codex", "openai", "stale")];
    let rows = accounts(&subs, &[], &[]);
    assert_eq!(
        account_status(&rows.subscriptions[0], false, false),
        (
            DotTone::Ok,
            "Ready",
            Some("Pro Lite, Usage out of date".to_owned())
        )
    );

    // A subscription without its sign-in needs RushDino's, while a CLI beside it stays ready.
    let subs = [plan("codex", "openai", "disconnected")];
    let clis = [cli("codex", "ready", None)];
    let rows = accounts(&subs, &clis, &[]);
    assert_eq!(
        account_status(&rows.subscriptions[0], false, false),
        (DotTone::Attention, "Sign in required", None)
    );
    assert_eq!(account_status(&rows.clis[0], false, false).1, "Ready");

    let clis = [cli("opencode", "needs_login", None)];
    let rows = accounts(&[], &clis, &[]);
    assert_eq!(
        account_status(&rows.clis[0], false, false),
        (DotTone::Idle, "Signed out", None)
    );

    let mut failed = cli("antigravity", "unknown", None);
    failed.note = Some("CLI timed out".to_owned());
    let clis = [failed];
    let rows = accounts(&[], &clis, &[]);
    assert_eq!(
        account_status(&rows.clis[0], false, false),
        (
            DotTone::Bad,
            "Check failed",
            Some("CLI timed out".to_owned())
        )
    );

    // Not installed: Install and its command carry the how-to; without a command (a Windows
    // server) the row says where to install it.
    let mut missing = cli("claude", "not_installed", None);
    missing.install_command = Some("curl -fsSL https://claude.ai/install.sh | bash".to_owned());
    let clis = [missing.clone()];
    let rows = accounts(&[], &clis, &[]);
    assert_eq!(
        account_status(&rows.clis[0], false, false),
        (DotTone::Idle, "Not installed", None)
    );
    missing.install_command = None;
    let clis = [missing];
    let rows = accounts(&[], &clis, &[]);
    assert_eq!(
        account_status(&rows.clis[0], false, true).2.as_deref(),
        Some("Install `claude` in a terminal on the server")
    );
    let clis = [cli("codex", "needs_login", None)];
    let rows = accounts(&[], &clis, &[]);
    assert_eq!(
        account_status(&rows.clis[0], false, true).2.as_deref(),
        None
    );

    let rows = accounts(&[], &[], &["vercel_api_key"]);
    assert_eq!(rows.keys[0].name, "Vercel AI Gateway");
    assert_eq!(
        account_status(&rows.keys[0], false, false),
        (DotTone::Ok, "Ready", Some("API key".to_owned()))
    );
}

#[test]
fn a_row_shows_the_quota_closest_to_running_out_and_reads_plans_aloud() {
    let mut sub = plan("claude-max", "anthropic", "available");
    sub.windows = vec![
        make_window("anthropic.five_hour", "Current session", 10.0, Some(300)),
        make_window("anthropic.seven_day", "Weekly", 65.0, Some(10080)),
    ];
    assert_eq!(
        headline_window(&sub).map(|w| w.label.as_str()),
        Some("Weekly")
    );
    sub.status = "disconnected".to_owned();
    assert_eq!(headline_window(&sub), None);

    assert_eq!(plan_label("prolite").as_deref(), Some("Pro Lite"));
    assert_eq!(plan_label("max_5x").as_deref(), Some("Max 5x"));
    assert_eq!(plan_label("plus").as_deref(), Some("Plus"));
    assert_eq!(plan_label("  "), None);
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
fn models_refreshes_once_per_visit_and_on_server_switch() {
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
    state.active_settings_section = SettingsSectionKind::Server;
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
fn connection_change_preserves_cache_on_same_server_reconnect() {
    use super::{ConnectionChange, classify_connection_change};
    use crate::state::ServerIdentity;

    let server_a: ServerIdentity = serde_json::from_value(json!({
        "profile_id": "a",
        "kind": "remote",
        "endpoint": "https://a.example",
    }))
    .unwrap();
    let server_b: ServerIdentity = serde_json::from_value(json!({
        "profile_id": "b",
        "kind": "remote",
        "endpoint": "https://b.example",
    }))
    .unwrap();

    assert_eq!(
        classify_connection_change(1, 1, Some(&server_a), Some(&server_a)),
        ConnectionChange::None
    );
    assert_eq!(
        classify_connection_change(1, 2, Some(&server_a), Some(&server_a)),
        ConnectionChange::ReconnectedSameServer
    );
    assert_eq!(
        classify_connection_change(1, 2, Some(&server_a), Some(&server_b)),
        ConnectionChange::SwitchedServer
    );
    assert_eq!(
        classify_connection_change(1, 1, None, Some(&server_a)),
        ConnectionChange::SwitchedServer
    );
    assert_eq!(
        classify_connection_change(1, 2, Some(&server_a), None),
        ConnectionChange::SwitchedServer
    );
}

#[test]
fn a_remote_server_says_how_it_is_reached_and_where_it_runs() {
    assert_eq!(network_label(true), "HTTPS, pinned certificate");
    assert_eq!(network_label(false), "HTTPS");

    let host: crate::models::chat::ServerHost = serde_json::from_value(json!({
        "name": "rushdino-test",
        "os": "linux",
        "arch": "x86_64",
        "version": "0.2.0",
        "platform": "Railway",
    }))
    .unwrap();
    assert_eq!(host.describe(), "rushdino-test, Linux x86_64, Railway");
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
        code_address("https://rushdino.example.com", &made),
        (Some("https://rushdino.example.com".to_owned()), None)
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
fn a_client_request_wins_over_the_open_panel_and_no_state_means_no_dialog() {
    use super::connectors::{ClientForm, Panel};
    use super::dialogs::{SettingsDialog, wanted_dialog};

    assert_eq!(wanted_dialog(None, None), None);
    assert_eq!(
        wanted_dialog(Some(&Panel::Key("gemini_api_key")), None),
        Some(SettingsDialog::Key("gemini_api_key"))
    );
    assert_eq!(
        wanted_dialog(Some(&Panel::Package("gmail".to_owned())), None),
        Some(SettingsDialog::Package("gmail".to_owned()))
    );
    assert_eq!(
        wanted_dialog(Some(&Panel::Edit("wiki".to_owned())), None),
        Some(SettingsDialog::Edit("wiki".to_owned()))
    );
    let client = ClientForm {
        connector: "github".to_owned(),
        setup_url: None,
        issuer: None,
    };
    assert_eq!(
        wanted_dialog(Some(&Panel::Custom), Some(&client)),
        Some(SettingsDialog::Client {
            connector: "github".to_owned(),
            setup_url: None,
            issuer: None,
        })
    );
}

#[test]
fn a_key_dialog_names_what_the_key_does_and_says_when_it_replaces_one() {
    use super::dialogs::key_text;

    let (title, label, note) = key_text("gemini_api_key", false);
    assert_eq!(title, "Add Image Generation");
    assert_eq!(label, "Gemini API key");
    assert_eq!(note, "Bots use it to make and edit images.");
    let (title, label, note) = key_text("openrouter_api_key", true);
    assert_eq!(title, "Replace OpenRouter Key");
    assert_eq!(label, "New OpenRouter API key");
    assert_eq!(note, "It replaces the saved key.");
}

#[test]
fn package_options_read_full_access_or_what_their_label_adds() {
    use super::dialogs::option_title;

    assert_eq!(option_title("Gmail", "Gmail"), "Full access");
    assert_eq!(option_title("Gmail", "Gmail (read only)"), "Read only");
    assert_eq!(
        option_title("GitHub", "Read-only GitHub"),
        "Read-only GitHub"
    );
}

#[test]
fn an_install_speaks_for_its_row_until_the_cli_is_found() {
    use super::cli_install::{CliInstall, install_status};
    let install = |state: &str, message: Option<&str>| CliInstall {
        id: "setup-1".to_owned(),
        cli: "claude".to_owned(),
        state: state.to_owned(),
        message: message.map(str::to_owned),
    };
    assert_eq!(
        install_status(&install("running", Some("Running the installer"))),
        Some((
            DotTone::Live,
            "Installing",
            Some("Running the installer".to_owned())
        ))
    );
    // Done waits for the next look at the CLIs instead of flashing "Not installed".
    assert_eq!(
        install_status(&install("done", None)).map(|(tone, label, _)| (tone, label)),
        Some((DotTone::Live, "Installing"))
    );
    assert!(install("done", None).busy());
    let failed = install_status(&install(
        "failed",
        Some("Could not download the installer from https://claude.ai/install.sh: timed out"),
    ))
    .expect("a failure shows");
    assert_eq!((failed.0, failed.1), (DotTone::Bad, "Install failed"));
    assert!(
        !failed.2.unwrap_or_default().contains("https://"),
        "the reason reads without the address"
    );
    assert_eq!(install_status(&install("cancelled", None)), None);
}

#[test]
fn the_install_dialog_names_the_site_its_script_comes_from() {
    use super::cli_install::script_host;
    assert_eq!(
        script_host("curl -fsSL https://claude.ai/install.sh | bash"),
        Some("claude.ai")
    );
    assert_eq!(
        script_host("curl -fsSL https://antigravity.google/cli/install.sh | bash"),
        Some("antigravity.google")
    );
    assert_eq!(script_host("codex login"), None);
}

fn sign_in(state: &str, message: Option<&str>) -> crate::models::CliSignInSession {
    crate::models::CliSignInSession {
        id: "s1".to_owned(),
        cli: "claude".to_owned(),
        state: state.to_owned(),
        url: None,
        code: None,
        asks_for_code: false,
        message: message.map(str::to_owned),
    }
}

#[test]
fn a_cli_sign_in_opens_only_https_pages_and_says_why_it_ended() {
    use super::cli_install::{openable_page, page_host, sign_in_failure};
    assert!(openable_page("https://auth.openai.com/codex/device"));
    assert!(!openable_page("http://auth.openai.com/codex/device"));
    assert!(!openable_page("file:///etc/passwd"));
    assert!(!openable_page("javascript:alert(1)"));
    assert_eq!(
        page_host("https://claude.ai/oauth/authorize?code=true").as_deref(),
        Some("claude.ai")
    );

    assert_eq!(sign_in_failure(&sign_in("waiting", None)), None);
    assert_eq!(sign_in_failure(&sign_in("done", None)), None);
    assert_eq!(
        sign_in_failure(&sign_in("failed", None)).as_deref(),
        Some("Sign-in did not finish.")
    );
    assert!(sign_in_failure(&sign_in("failed", Some("The code was not accepted"))).is_some());
    assert_eq!(
        sign_in_failure(&sign_in("cancelled", None)).as_deref(),
        Some("Sign-in was stopped.")
    );
    assert!(!sign_in("waiting", None).finished());
    assert!(sign_in("failed", None).finished());
}

#[test]
fn a_cli_sign_in_reads_the_servers_setup_view() {
    let session: crate::models::CliSignInSession = serde_json::from_value(json!({
        "id": "abc",
        "cli": "claude",
        "kind": "sign_in",
        "state": "waiting",
        "url": "https://claude.ai/oauth/authorize?code=true",
        "code": null,
        "asksForCode": true,
        "message": null,
    }))
    .expect("the server's SetupView");
    assert_eq!(session.state, "waiting");
    assert!(session.asks_for_code);
    assert_eq!(session.code, None);
    assert!(!session.finished());

    let cli: crate::models::CliProviderStatus = serde_json::from_value(json!({
        "id": "codex", "name": "OpenAI Codex", "binary": "codex", "installed": true,
        "authState": "needs_login", "loginCommand": "codex login", "signInFromApp": true,
        "observedAt": "2026-12-14T00:00:00Z",
    }))
    .expect("a CLI status");
    assert!(cli.sign_in_from_app);
}

#[test]
fn the_sign_in_button_follows_the_run() {
    use super::cli_install::SignInStep;
    assert_eq!(SignInStep::of(None, false), SignInStep::Start);
    assert_eq!(SignInStep::Start.label(), "Sign In");
    assert!(SignInStep::Start.enabled());

    // Starting, then Codex waiting on its page: nothing to press.
    assert_eq!(
        SignInStep::of_run(true, None, true, false),
        SignInStep::Waiting
    );
    let mut codex = sign_in("waiting", None);
    codex.cli = "codex".to_owned();
    codex.code = Some("WXYZ-1234".to_owned());
    let step = SignInStep::of_run(true, Some(&codex), false, false);
    assert_eq!(
        (step, step.label(), step.enabled()),
        (SignInStep::Waiting, "Signing In…", false)
    );

    // Claude Code waiting for the page's code: Finish sign-in once one is typed and not sent.
    let mut claude = sign_in("waiting", None);
    claude.asks_for_code = true;
    let empty = SignInStep::of_run(true, Some(&claude), false, false);
    assert_eq!(empty.label(), "Finish Sign-In");
    assert!(!empty.enabled());
    assert!(SignInStep::of_run(true, Some(&claude), false, true).enabled());
    assert!(!SignInStep::of_run(true, Some(&claude), true, true).enabled());

    // Ended without a sign-in, or could not start: Try again.
    let failed = SignInStep::of_run(false, Some(&sign_in("failed", None)), false, false);
    assert_eq!((failed.label(), failed.enabled()), ("Try Again", true));
    assert_eq!(
        SignInStep::of_run(false, None, false, false),
        SignInStep::Retry
    );
}

#[test]
fn an_install_keeps_its_row_while_it_runs_even_once_the_cli_shows_up() {
    use super::cli_install::{CliInstall, row_install};
    let install = |state: &str| CliInstall {
        id: "setup-1".to_owned(),
        cli: "antigravity".to_owned(),
        state: state.to_owned(),
        message: None,
    };
    let agy = |auth_state: &str| cli("antigravity", auth_state, None);
    let running = install("running");
    // The installer put the binary in place but has not ended: the row still says Installing.
    assert_eq!(
        row_install(Some(&running), &agy("needs_login")),
        Some(&running)
    );
    assert_eq!(
        row_install(Some(&running), &agy("not_installed")),
        Some(&running)
    );
    let failed = install("failed");
    assert_eq!(
        row_install(Some(&failed), &agy("not_installed")),
        Some(&failed)
    );
    // A failure is old news once the CLI is found.
    assert_eq!(row_install(Some(&failed), &agy("needs_login")), None);
    let other = cli("opencode", "not_installed", None);
    assert_eq!(row_install(Some(&running), &other), None);
}

#[test]
fn an_item_row_keeps_one_height_whether_its_status_shows_or_not() {
    use gpui::{IntoElement as _, Styled as _, px};

    use super::components::{
        ROW_MIN_HEIGHT, item_row_min_height, settings_row, settings_row_with_leading, status_line,
    };
    use crate::theme::RushTheme;

    fn min_height(style: &gpui::StyleRefinement) -> Option<gpui::Pixels> {
        match style.min_size.height {
            Some(gpui::Length::Definite(gpui::DefiniteLength::Absolute(
                gpui::AbsoluteLength::Pixels(px),
            ))) => Some(px),
            _ => None,
        }
    }

    let rush = RushTheme::dark();
    let logo = || Some(gpui::div().into_any_element());
    let mut set_up = settings_row_with_leading(logo(), "Google Antigravity", None, None, [], &rush);
    let mut installing = settings_row_with_leading(
        logo(),
        "Google Antigravity",
        Some(status_line(
            DotTone::Live,
            "Installing",
            Some("Running the installer"),
            false,
            &rush,
        )),
        None,
        [],
        &rush,
    );
    // The label's line, the gap, the status line's and the padding above and below.
    assert_eq!(item_row_min_height(), px(18.0 + 4.0 + 16.0 + 2.0 * 12.0));
    assert_eq!(min_height(set_up.style()), Some(item_row_min_height()));
    assert_eq!(min_height(installing.style()), Some(item_row_min_height()));
    // Plain setting rows without a logo stay one line tall.
    let mut plain = settings_row("Launch at login", None, None, [], &rush);
    assert_eq!(min_height(plain.style()), Some(ROW_MIN_HEIGHT));
}
