use serde_json::json;

use super::*;

#[cfg(unix)]
#[tokio::test]
async fn dreaming_reads_and_caches_claude_supported_models_without_a_turn() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("claude");
    std::fs::write(&bin, r##"#!/bin/sh
IFS= read -r request
case "$request" in *'"subtype":"initialize"'*) ;; *) exit 1 ;; esac
echo call >> "$HOME/calls"
printf '%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"rushdino_control","response":{"models":[{"value":"sonnet","displayName":"Sonnet"},{"value":"default","displayName":"Default"}]}}}'
"##).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let probe = LocalCliProbe {
        home: home.path().to_owned(),
        search_dirs: vec![],
    };
    let cache = CliProvidersCache::default();
    let models = cache.claude_supported_models(&probe, &bin).await.unwrap();
    assert_eq!(models[0].id, "default");
    assert_eq!(
        cache.claude_supported_models(&probe, &bin).await.unwrap(),
        models
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join("calls"))
            .unwrap()
            .lines()
            .count(),
        1
    );

    let config = AppConfig::default();
    let mut status = base_status("claude", "Claude", "claude", "claude login", Some(&bin));
    status.auth_state = CliAuthState::Ready;
    status.auth_method = Some("oauth".into());
    status.models = models;
    let selected = resolve_available_from_status(
        &config,
        &probe,
        &status,
        "claude",
        "cli:claude",
        Some("removed"),
    )
    .unwrap();
    assert!(
        matches!(selected.provider_config, ProviderConfig::CliHeadless { model, .. } if model == "default")
    );
    status.models.clear();
    assert!(
        resolve_available_from_status(&config, &probe, &status, "claude", "cli:claude", None)
            .is_err()
    );
}

#[test]
fn dreaming_uses_the_available_codex_default_and_rejects_unavailable_accounts() {
    let config = AppConfig::default();
    let probe = LocalCliProbe::from_config(&config.local_clis);
    let mut status = base_status(
        "codex",
        "Codex",
        "codex",
        "codex login",
        Some(std::path::Path::new("/tmp/codex")),
    );
    status.auth_state = CliAuthState::Ready;
    status.auth_method = Some("oauth".into());
    status.models = parse_codex_model_list(&json!({"data": [
        {"id":"gpt-6.2-astra", "isDefault":false},
        {"id":"gpt-6.2-sol", "isDefault":true}
    ]}));
    let choose = |status: &CliProviderStatus, preferred| {
        resolve_available_from_status(&config, &probe, status, "codex", "cli:codex", preferred)
    };
    let model = |resolved: crate::provider_runtime::ResolvedRuntimeProvider| match resolved
        .provider_config
    {
        ProviderConfig::CliHeadless { model, .. } => model,
        _ => panic!("expected CLI provider"),
    };
    assert_eq!(
        model(choose(&status, Some("gpt-6.2-astra")).unwrap()),
        "gpt-6.2-astra"
    );
    assert_eq!(
        model(choose(&status, Some("removed")).unwrap()),
        "gpt-6.2-sol"
    );
    status.models = parse_codex_model_list(&json!({"data": [
        {"id":"gpt-6.2-astra", "isDefault":true},
        {"id":"gpt-6.3-astra", "isDefault":false}
    ]}));
    assert_eq!(model(choose(&status, None).unwrap()), "gpt-6.3-astra");
    assert_eq!(
        model(choose(&status, Some("gpt-6.2-astra")).unwrap()),
        "gpt-6.2-astra"
    );
    let stale = AppConfig {
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "cli:codex".into(),
            model: "gpt-6-luna".into(),
        }),
        ..AppConfig::default()
    };
    let select =
        |requested| resolve_from_status(&stale, &probe, &status, "codex", "cli:codex", requested);
    assert_eq!(model(select(None).unwrap()), "gpt-6.3-astra");
    assert!(select(Some("gpt-6-luna")).is_err());
    status.auth_state = CliAuthState::NeedsLogin;
    assert!(choose(&status, Some("gpt-6.2-astra")).is_err());
    status.auth_state = CliAuthState::Ready;
    status.models.clear();
    assert!(choose(&status, None).is_err());
}

#[test]
fn parses_claude_auth_status_even_with_trailing_bytes() {
    let stdout = br#"{
"loggedIn":true,
"authMethod":"claude.ai",
"email":"operator@example.com",
"subscriptionType":"max",
"planTier":"max_5x"
}
B "#;
    let parsed = parse_claude_auth_status(Some(0), stdout, b"");
    assert_eq!(parsed.auth_state, CliAuthState::Ready);
    assert_eq!(parsed.auth_method.as_deref(), Some("oauth"));
    assert_eq!(parsed.account.as_deref(), Some("operator@example.com"));
    assert_eq!(parsed.plan.as_deref(), Some("Max (5x)"));

    let logged_out = br#"{"loggedIn":false,"authMethod":"none"}"#;
    let parsed_out = parse_claude_auth_status(Some(1), logged_out, b"");
    assert_eq!(parsed_out.auth_state, CliAuthState::NeedsLogin);
}

#[test]
fn parses_codex_login_status_variants() {
    let ok = parse_codex_login_status(Some(0), b"Logged in using ChatGPT\n", b"");
    assert_eq!(ok.auth_state, CliAuthState::Ready);
    assert_eq!(ok.auth_method.as_deref(), Some("oauth"));
    assert_eq!(ok.account.as_deref(), Some("ChatGPT"));

    let api_key = parse_codex_login_status(Some(0), b"Logged in using API key\n", b"");
    assert_eq!(api_key.auth_state, CliAuthState::Ready);
    assert_eq!(api_key.auth_method.as_deref(), Some("api_key"));

    let out = parse_codex_login_status(Some(1), b"Not logged in\n", b"");
    assert_eq!(out.auth_state, CliAuthState::NeedsLogin);
}

#[test]
fn parses_codex_model_list_and_rate_limits() {
    let models_json = json!({
        "data": [
            { "id": "gpt-6.2-sol", "model": "gpt-6.2-sol", "displayName": "GPT 6.2 Sol", "hidden": false },
            { "id": "gpt-6.1-terra", "hidden": false },
            { "id": "gpt-6.3-astra", "hidden": true }
        ]
    });
    let models = parse_codex_model_list(&models_json);
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "gpt-6.2-sol");
    assert_eq!(models[0].label.as_deref(), Some("GPT 6.2 Sol"));

    let limits_json = json!({
        "rateLimits": {
            "limitId": "codex",
            "planType": "plus",
            "primary": { "usedPercent": 82.0, "windowDurationMins": 300, "resetsAt": 1_800_000_000 },
            "secondary": { "usedPercent": 45.0, "windowDurationMins": 10080, "resetsAt": 1_800_500_000 },
            "credits": { "hasCredits": true, "unlimited": false, "balance": "52851.69" }
        },
        "rateLimitsByLimitId": {
            "codex": {
                "limitId": "codex",
                "primary": { "usedPercent": 82.0, "windowDurationMins": 300, "resetsAt": 1_800_000_000 }
            },
            "spark": {
                "limitId": "spark",
                "limitName": "Spark",
                "primary": { "usedPercent": 10.0, "windowDurationMins": 300, "resetsAt": 1_800_000_000 }
            }
        }
    });
    let snap = parse_codex_cli_rate_limits(&limits_json).expect("parse codex limits");
    assert_eq!(snap.plan_type.as_deref(), Some("Plus"));
    assert_eq!(snap.windows.len(), 3);
    assert_eq!(snap.windows[0].id, "codex.primary");
    assert_eq!(snap.windows[0].label, "5-hour");
    assert_eq!(snap.windows[1].id, "codex.secondary");
    assert_eq!(snap.windows[1].label, "7-day");
    assert_eq!(snap.windows[2].id, "spark.primary");
    assert_eq!(snap.windows[2].label, "Spark 5-hour");
    let credits = snap.credits.expect("credits");
    assert_eq!(credits.balance, Some(52851.69));
    assert_eq!(credits.unit.as_deref(), Some("credits"));
}

#[test]
fn parses_claude_control_usage_response() {
    let payload = json!({
        "rate_limits_available": true,
        "subscription_type": "max",
        "rate_limits": {
            "five_hour": { "utilization": 12.0, "resets_at": "2026-12-03T11:00:00Z" },
            "seven_day": { "utilization": 35.0, "resets_at": "2026-12-04T03:00:00Z" },
            "extra_usage": { "is_enabled": true, "used_credits": 1500.0, "monthly_limit": 5000.0 }
        }
    });
    let snap = parse_claude_cli_usage(&payload).expect("parse claude usage");
    assert_eq!(snap.plan_type.as_deref(), Some("max"));
    assert_eq!(snap.windows.len(), 2);
    assert_eq!(snap.windows[0].id, "anthropic.five_hour");
    assert_eq!(snap.windows[0].used_percent, 12.0);
    assert_eq!(snap.windows[1].id, "anthropic.seven_day");
    assert_eq!(snap.windows[1].used_percent, 35.0);
    let credits = snap.credits.expect("extra usage");
    assert_eq!(credits.used, Some(15.0));
    assert_eq!(credits.limit, Some(50.0));
    assert_eq!(credits.balance, Some(35.0));
    assert_eq!(credits.unit.as_deref(), Some("usd"));
}

#[test]
fn parses_agy_models_and_usage_json_with_epoch_zero_filtered() {
    let models_text = "\
Fetching available models...
gemini-4-neon-high\tGemini 4 Neon (High)
claude-opus-5-5-low\tClaude Opus 5.5 (Low)
";
    let models = parse_agy_models(models_text);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "gemini-4-neon-high");
    assert_eq!(models[0].label.as_deref(), Some("Gemini 4 Neon (High)"));

    let usage_json = br#"{
        "status": "SUCCESS",
        "command": {
            "name": "usage",
            "data": {
                "groups": [
                    {
                        "name": "Gemini Models",
                        "buckets": [
                            { "id": "gemini-weekly", "window": "weekly", "remaining_fraction": 0.48, "reset_time": "2026-12-08T06:04:44Z" },
                            { "id": "gemini-5h", "window": "5h", "remaining_fraction": 0.96, "reset_time": "2026-12-03T11:02:34Z" }
                        ]
                    },
                    {
                        "name": "Claude and GPT models",
                        "buckets": [
                            { "id": "3p-weekly", "window": "weekly", "remaining_fraction": 1.0, "reset_time": "1970-01-01T00:00:00Z" }
                        ]
                    }
                ]
            }
        }
    }"#;
    let snap = parse_agy_cli_usage(usage_json).expect("parse agy usage");
    assert_eq!(snap.windows.len(), 3);
    // 5-hour comes first inside Gemini group.
    assert_eq!(snap.windows[0].label, "Gemini · 5-hour");
    assert!((snap.windows[0].used_percent - 4.0).abs() < 1e-6);
    assert_eq!(snap.windows[0].window_duration_mins, Some(300));
    assert_eq!(
        snap.windows[0].resets_at.as_deref(),
        Some("2026-12-03T11:02:34Z")
    );
    assert_eq!(snap.windows[1].label, "Gemini · Weekly");
    assert!((snap.windows[1].used_percent - 52.0).abs() < 1e-6);
    assert_eq!(snap.windows[1].window_duration_mins, Some(10080));
    assert_eq!(snap.windows[2].label, "Claude & GPT · Weekly");
    assert_eq!(
        snap.windows[2].resets_at, None,
        "epoch-0 reset must be omitted"
    );
}

#[test]
fn parses_opencode_models_and_auth_list() {
    let models = parse_opencode_models("opencode/big-pickle\nopencode/flint-40b-free\n");
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "opencode/big-pickle");

    assert!(parse_opencode_auth_list("No authenticated integrations\n").is_empty());
    assert_eq!(
        parse_opencode_auth_list("anthropic  oauth\nopenai  api\n"),
        vec!["anthropic", "openai"]
    );
}

#[test]
fn synthesizes_only_ready_cli_profiles() {
    let statuses = vec![
        CliProviderStatus {
            id: "codex".to_owned(),
            name: "Codex".to_owned(),
            binary: "codex".to_owned(),
            installed: true,
            path: Some("/usr/local/bin/codex".to_owned()),
            version: None,
            auth_state: CliAuthState::Ready,
            auth_method: Some("oauth".to_owned()),
            account: None,
            plan: None,
            login_command: "codex login".to_owned(),
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
            note: None,
            models: vec![CliModelEntry {
                id: "gpt-6.2-sol".to_owned(),
                label: Some("GPT 6.2 Sol".to_owned()),
            }],
            observed_at: "2026-12-03T00:00:00Z".to_owned(),
        },
        CliProviderStatus {
            id: "claude".to_owned(),
            name: "Claude Code".to_owned(),
            binary: "claude".to_owned(),
            installed: true,
            path: Some("/usr/local/bin/claude".to_owned()),
            version: None,
            auth_state: CliAuthState::Ready,
            auth_method: Some("oauth".to_owned()),
            account: None,
            plan: None,
            login_command: "claude auth login".to_owned(),
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
            note: None,
            models: vec![],
            observed_at: "2026-12-03T00:00:00Z".to_owned(),
        },
        CliProviderStatus {
            id: "antigravity".to_owned(),
            name: "Google Antigravity".to_owned(),
            binary: "agy".to_owned(),
            installed: true,
            path: Some("/usr/local/bin/agy".to_owned()),
            version: None,
            auth_state: CliAuthState::Ready,
            auth_method: Some("oauth".to_owned()),
            account: None,
            plan: None,
            login_command: "agy".to_owned(),
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
            note: None,
            models: vec![CliModelEntry {
                id: "gemini-4-neon-high".to_owned(),
                label: Some("Gemini 4 Neon (High)".to_owned()),
            }],
            observed_at: "2026-12-03T00:00:00Z".to_owned(),
        },
        CliProviderStatus {
            id: "opencode".to_owned(),
            name: "OpenCode".to_owned(),
            binary: "opencode".to_owned(),
            installed: true,
            path: Some("/usr/local/bin/opencode".to_owned()),
            version: None,
            auth_state: CliAuthState::NeedsLogin,
            auth_method: None,
            account: None,
            plan: None,
            login_command: "opencode auth login".to_owned(),
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
            note: None,
            models: vec![],
            observed_at: "2026-12-03T00:00:00Z".to_owned(),
        },
    ];

    let all = virtual_cli_profiles(&statuses);
    let ids: Vec<_> = all.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["cli:codex", "cli:claude", "cli:antigravity"]);

    let (claude_prof, claude_models) = cli_profile_models_for_status(
        statuses.iter().find(|s| s.id == "claude").unwrap(),
        "claude",
    )
    .expect("claude catalog");
    assert_eq!(claude_prof.provider_kind, Provider::Anthropic);
    assert!(
        !claude_models.is_empty(),
        "claude falls back to static catalog"
    );

    let (agy_prof, agy_models) = cli_profile_models_for_status(
        statuses.iter().find(|s| s.id == "antigravity").unwrap(),
        "antigravity",
    )
    .expect("agy catalog");
    assert_eq!(agy_prof.provider_kind, Provider::Antigravity);
    assert_eq!(agy_models.len(), 1);
    assert_eq!(agy_models[0].id, "gemini-4-neon-high");
}

#[test]
fn opencode_cli_catalog_marks_free_models() {
    let status = CliProviderStatus {
        id: "opencode".to_owned(),
        name: "OpenCode".to_owned(),
        binary: "opencode".to_owned(),
        installed: true,
        path: Some("/usr/local/bin/opencode".to_owned()),
        version: Some("opencode 1.0".to_owned()),
        auth_state: CliAuthState::Ready,
        auth_method: Some("local".to_owned()),
        account: None,
        plan: None,
        login_command: "opencode auth login".to_owned(),
        install_command: None,
        install_guide: None,
        sign_in_from_app: false,
        note: None,
        models: vec![
            CliModelEntry {
                id: "opencode/big-pickle".to_owned(),
                label: None,
            },
            CliModelEntry {
                id: "opencode/flint-40b-free".to_owned(),
                label: None,
            },
            CliModelEntry {
                id: "opencode/claude-opus-4-6".to_owned(),
                label: None,
            },
            CliModelEntry {
                id: "openrouter/deepseek/deepseek-chat:free".to_owned(),
                label: None,
            },
        ],
        observed_at: "2026-12-16T00:00:00Z".to_owned(),
    };
    let (_, models) = cli_profile_models_for_status(&status, "opencode").expect("opencode catalog");
    assert_eq!(models[0].is_free, Some(true));
    assert_eq!(models[1].is_free, Some(true));
    assert_eq!(models[2].is_free, Some(false));
    assert_eq!(models[3].is_free, Some(true));
}

#[cfg(unix)]
#[tokio::test]
async fn resolve_cli_provider_probes_only_target_cli_and_reuses_cache() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let claude_calls = dir.path().join("claude-calls.log");
    let codex_calls = dir.path().join("codex-calls.log");

    let claude_shim = bin_dir.join("claude");
    std::fs::write(
        &claude_shim,
        format!(
            "#!/bin/sh\necho \"$*\" >> \"{}\"\nif [ \"$1\" = \"--version\" ]; then echo \"claude 2.0\"; exit 0; fi\nif [ \"$1\" = \"auth\" ]; then echo '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\"}}'; exit 0; fi\nexit 0\n",
            claude_calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&claude_shim, std::fs::Permissions::from_mode(0o755)).unwrap();

    let codex_shim = bin_dir.join("codex");
    std::fs::write(
        &codex_shim,
        format!(
            "#!/bin/sh\necho \"$*\" >> \"{}\"\nexit 1\n",
            codex_calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&codex_shim, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut config = AppConfig::default();
    config.local_clis.bin_dirs = vec![bin_dir];
    config.local_clis.home = Some(dir.path().to_path_buf());
    config.local_clis.discover_system_paths = false;

    let cache = CliProvidersCache::default();
    let first = resolve_cli_provider(&config, Some(&cache), "cli:claude", None)
        .await
        .expect("resolve cli:claude");
    assert_eq!(first.profile_id, "cli:claude");
    assert!(
        !codex_calls.exists(),
        "resolving cli:claude must never spawn codex"
    );
    let first_log = std::fs::read_to_string(&claude_calls).unwrap();
    let first_lines = first_log.lines().count();
    assert!(first_lines >= 1);

    let second = resolve_cli_provider(&config, Some(&cache), "cli:claude", None)
        .await
        .expect("cached resolve cli:claude");
    assert_eq!(second.profile_id, "cli:claude");
    let second_log = std::fs::read_to_string(&claude_calls).unwrap();
    assert_eq!(
        second_log.lines().count(),
        first_lines,
        "second resolution must reuse CliProvidersCache without spawning claude"
    );
    let probe = LocalCliProbe::for_model_selection(&config.local_clis);
    cache
        .profile_models(&probe, "cli:claude", false)
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&claude_calls).unwrap(), second_log);
    cache
        .profile_models(&probe, "cli:claude", true)
        .await
        .unwrap();
    assert!(
        std::fs::read_to_string(&claude_calls)
            .unwrap()
            .lines()
            .count()
            > first_lines
    );
    assert!(
        !codex_calls.exists(),
        "Refreshing one catalog must not probe other CLIs"
    );
}
