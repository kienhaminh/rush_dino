use std::path::PathBuf;
use std::sync::Arc;

use gpui::{AppContext as _, VisualTestAppContext, px, size};
use gpui_component::Root;
use gpui_kit_assets::AllAssets;

use rushdino_desktop::models::{
    AgentMood, AgentSummary, BundledSpaceSpec, ChatMessage, ChatRole, ConversationState,
    ConversationSummary, HealthResponse, ItemHealth, LocalCliSummary, QuotaCredits, QuotaWindow,
    SpaceBotSummary, SpaceScreenSpec, SpaceView, SubscriptionMetrics, SystemCapabilitiesResponse,
};
use rushdino_desktop::shell::RootShell;
use rushdino_desktop::state::{AppState, NavSection, ServerStatus, SettingsSectionKind};
use rushdino_desktop::theme::{self, AppearancePreference};
use rushdino_desktop::{fonts, fonts::UI_FONT_FAMILY};

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                "/Users/kien.ha/.gemini/antigravity/brain/7df98f36-bb30-4067-9ba7-895799e50a55/scratch/gpui_snapshots",
            )
        });
    std::fs::create_dir_all(&out_dir).expect("create screenshot output dir");

    let mut cx = VisualTestAppContext::with_asset_source(
        gpui_platform::current_platform(false),
        Arc::new(AllAssets),
    );

    let app_state = cx.update(|app| {
        fonts::register_fonts(app).expect("register fonts");
        gpui_component::init(app);
        theme::init_theme(app);

        let entity = app.new(|_| build_fixture_state());
        theme::apply_appearance(AppearancePreference::Dark, None, app);
        entity
    });

    let window = cx
        .open_offscreen_window(size(px(1240.0), px(820.0)), |window, app| {
            let shell = app.new(|cx| RootShell::new(app_state.clone(), window, cx));
            app.new(|cx| Root::new(shell, window, cx))
        })
        .expect("open offscreen RushDino window");

    let any_window = window.into();

    // 1. Home / Chat Dark
    capture(&mut cx, any_window, &out_dir.join("home_dark.png"));

    // 2. Spaces Dark
    cx.update(|app| {
        app_state.update(app, |s, cx| s.navigate(NavSection::Spaces, cx));
    });
    capture(&mut cx, any_window, &out_dir.join("spaces_dark.png"));

    // 3. Settings General Dark
    cx.update(|app| {
        app_state.update(app, |s, cx| s.navigate_settings(SettingsSectionKind::General, cx));
    });
    capture(
        &mut cx,
        any_window,
        &out_dir.join("settings_general_dark.png"),
    );

    // 4. Settings Providers Dark
    cx.update(|app| {
        app_state.update(app, |s, cx| {
            s.navigate_settings(SettingsSectionKind::Providers, cx)
        });
    });
    capture(
        &mut cx,
        any_window,
        &out_dir.join("settings_providers_dark.png"),
    );

    // 5. Home Light
    cx.update_window(any_window, |_, window, app| {
        app_state.update(app, |s, cx| {
            s.navigate(NavSection::Chat, cx);
            s.set_appearance(AppearancePreference::Light, Some(window), cx);
        });
    })
    .expect("switch to light mode");
    capture(&mut cx, any_window, &out_dir.join("home_light.png"));

    println!(
        "Saved GPUI visual snapshots to {} (font={UI_FONT_FAMILY})",
        out_dir.display()
    );
}

fn capture(cx: &mut VisualTestAppContext, window: gpui::AnyWindowHandle, path: &std::path::Path) {
    for _ in 0..3 {
        cx.update(|app| app.refresh_windows());
        cx.run_until_parked();
    }
    let image = cx
        .capture_screenshot(window)
        .expect("Metal offscreen capture_screenshot");
    image.save(path).expect("save screenshot png");
    println!("captured {}", path.display());
}

fn build_fixture_state() -> AppState {
    let mut state = AppState::new_idle();
    let health = HealthResponse {
        status: "ok".to_owned(),
        version: Some("0.1.3".to_owned()),
        provider: Some("openai".to_owned()),
        chat_ready: Some(true),
        connection_required: Some(false),
        shell_sandbox: Some(true),
        shell_fence: Some("seatbelt".to_owned()),
        uptime_secs: Some(120),
        effective_profile_id: Some("codex-prolite".to_owned()),
        runtime_unavailable_error: None,
    };
    state.health = Some(health.clone());
    state.server_status = ServerStatus::Ready(health);
    state.feed_connected = true;
    state.active_section = NavSection::Chat;
    state.active_conversation_id = "desktop".to_owned();
    state.active_bot_id = Some("main".to_owned());

    state.conversations = vec![ConversationSummary {
        id: "desktop".to_owned(),
        title: Some("Dino".to_owned()),
        owner_id: Some("local".to_owned()),
        source: "desktop".to_owned(),
        kind: "user".to_owned(),
        created_at: Some("2026-11-29T18:02:00Z".to_owned()),
        updated_at: Some("2026-11-29T18:05:00Z".to_owned()),
        parent_id: None,
    }];

    state.agents = vec![
        fixture_agent(
            "main",
            "Dino",
            "Primary operator assistant",
            None,
            false,
            Some("Auto (gpt-6.2-sol)"),
            Some("Default"),
        ),
        fixture_agent(
            "architect",
            "Architect",
            "The Web task remains blocked on schema sign-off.",
            None,
            false,
            Some("claude-opus-4-6"),
            Some("high"),
        ),
        fixture_agent(
            "builder",
            "Builder",
            "Acknowledged. The docs draft and crate checks are green.",
            Some("build"),
            false,
            Some("gpt-5.3-codex"),
            Some("medium"),
        ),
        fixture_agent(
            "build-lead",
            "Build Lead",
            "Coordinates implementation, review, and test sign-off.",
            Some("build"),
            true,
            None,
            None,
        ),
        fixture_agent(
            "linh-nguyen",
            "Linh Nguyễn",
            "Soạn và biên tập bản thảo bài viết sản phẩm.",
            None,
            false,
            None,
            None,
        ),
        fixture_agent(
            "reviewer",
            "Reviewer",
            "Changes requested before sign-off on migration lock.",
            Some("build"),
            false,
            None,
            None,
        ),
    ];

    state.messages = vec![
        ChatMessage {
            id: "m1".to_owned(),
            role: ChatRole::Assistant,
            content: "Em đã kiểm tra danh sách session `3e8379` và `de84b4`. Nếu anh muốn dọn gọn, phương án an toàn là chuyển `de84b4` từ `building` sang `blocked` và ghi chú cả hai đã dừng.".to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some("2026-11-29T18:00:00Z".to_owned()),
            trace_id: None,
        },
        ChatMessage {
            id: "m2".to_owned(),
            role: ChatRole::User,
            content: "không cần care đâu, cứ dọn đi".to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some("2026-11-29T18:01:00Z".to_owned()),
            trace_id: None,
        },
        ChatMessage {
            id: "m3".to_owned(),
            role: ChatRole::Assistant,
            content: "Xóa được rồi anh. Build xác nhận đã xóa cả `3e8379` (`RushDino-bots`) và `de84b4` (`RushDino-selfdev`). Worktree của `3e8379` cũng đã được dọn.".to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some("2026-11-29T18:02:30Z".to_owned()),
            trace_id: None,
        },
        ChatMessage {
            id: "m4".to_owned(),
            role: ChatRole::User,
            content: "thử kiểm tra lại xem".to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some("2026-11-29T18:03:00Z".to_owned()),
            trace_id: None,
        },
    ];

    state.conversation_state = Some(ConversationState {
        active_run: None,
        pending_input_requests: Vec::new(),
        latest_metrics: None,
        epoch_id: None,
    });

    state.spaces = vec![SpaceView {
        id: "build".to_owned(),
        version: Some("0.4.0".to_owned()),
        description: "Project folders, per-session branches and a Main-led build team.".to_owned(),
        installed: true,
        enabled: true,
        screens: vec![SpaceScreenSpec {
            id: "build".to_owned(),
            label: "Build".to_owned(),
            route: "/spaces/build".to_owned(),
            icon: "code".to_owned(),
        }],
        lead_bot: Some("build-lead".to_owned()),
        bots: vec![
            SpaceBotSummary {
                id: "build-lead".to_owned(),
                name: "Build Lead".to_owned(),
                lead: true,
            },
            SpaceBotSummary {
                id: "builder".to_owned(),
                name: "Builder".to_owned(),
                lead: false,
            },
            SpaceBotSummary {
                id: "build-qa".to_owned(),
                name: "QA Tester".to_owned(),
                lead: false,
            },
            SpaceBotSummary {
                id: "reviewer".to_owned(),
                name: "Reviewer".to_owned(),
                lead: false,
            },
            SpaceBotSummary {
                id: "eng-lead".to_owned(),
                name: "Engineer Lead".to_owned(),
                lead: false,
            },
        ],
        error: None,
    }];

    state.space_catalog = vec![
        BundledSpaceSpec {
            id: "research".to_owned(),
            version: "0.1.0".to_owned(),
            description: "Experiment projects, one branch per experiment, and the runs, metrics and papers the team records.".to_owned(),
            source: "spaces/research".to_owned(),
        },
        BundledSpaceSpec {
            id: "office".to_owned(),
            version: "0.2.0".to_owned(),
            description: "Pages in a tree, a block editor with to-dos and inline tables, and Dino beside every page.".to_owned(),
            source: "spaces/office".to_owned(),
        },
        BundledSpaceSpec {
            id: "design".to_owned(),
            version: "0.1.0".to_owned(),
            description: "Design files as folders of SVG and HTML frames, drawn by bots.".to_owned(),
            source: "spaces/design".to_owned(),
        },
    ];

    state.subscriptions = vec![
        SubscriptionMetrics {
            profile_id: "codex-prolite".to_owned(),
            profile_name: "OpenAI Codex".to_owned(),
            provider: "openai".to_owned(),
            plan_type: Some("prolite".to_owned()),
            status: "available".to_owned(),
            observed_at: None,
            error: None,
            windows: vec![QuotaWindow {
                id: "codex.secondary".to_owned(),
                label: "Weekly usage".to_owned(),
                used_percent: 82.0,
                window_duration_mins: Some(10080),
                resets_at: Some("2026-12-03T06:00:00Z".to_owned()),
            }],
            credits: Some(QuotaCredits {
                has_credits: true,
                unlimited: false,
                balance: Some(52_851.69),
                used: None,
                limit: None,
                unit: Some("credits".to_owned()),
            }),
        },
        SubscriptionMetrics {
            profile_id: "claude-max".to_owned(),
            profile_name: "Claude Code".to_owned(),
            provider: "anthropic".to_owned(),
            plan_type: Some("max".to_owned()),
            status: "available".to_owned(),
            observed_at: None,
            error: None,
            windows: vec![
                QuotaWindow {
                    id: "anthropic.five_hour".to_owned(),
                    label: "Current session".to_owned(),
                    used_percent: 0.0,
                    window_duration_mins: Some(300),
                    resets_at: None,
                },
                QuotaWindow {
                    id: "anthropic.seven_day".to_owned(),
                    label: "Weekly".to_owned(),
                    used_percent: 35.0,
                    window_duration_mins: Some(10080),
                    resets_at: Some("2026-12-03T18:00:00Z".to_owned()),
                },
            ],
            credits: None,
        },
    ];

    state.capabilities = Some(SystemCapabilitiesResponse {
        active_provider: Some("openai".to_owned()),
        effective_profile_id: Some("codex-prolite".to_owned()),
        local_clis: vec![
            LocalCliSummary {
                id: "codex".to_owned(),
                binary: "codex".to_owned(),
                available: true,
                path: Some("/opt/homebrew/bin/codex".to_owned()),
                capabilities: vec!["chat".to_owned(), "exec".to_owned()],
                usage_hint: "codex exec --full-auto".to_owned(),
            },
            LocalCliSummary {
                id: "claude".to_owned(),
                binary: "claude".to_owned(),
                available: true,
                path: Some("/opt/homebrew/bin/claude".to_owned()),
                capabilities: vec!["chat".to_owned(), "code".to_owned()],
                usage_hint: "claude -p".to_owned(),
            },
            LocalCliSummary {
                id: "agy".to_owned(),
                binary: "agy".to_owned(),
                available: false,
                path: None,
                capabilities: vec!["ide".to_owned()],
                usage_hint: "Not installed on PATH".to_owned(),
            },
            LocalCliSummary {
                id: "opencode".to_owned(),
                binary: "opencode".to_owned(),
                available: true,
                path: Some("/usr/local/bin/opencode".to_owned()),
                capabilities: vec!["code".to_owned()],
                usage_hint: "opencode run".to_owned(),
            },
        ],
    });

    state
}

fn fixture_agent(
    id: &str,
    name: &str,
    description: &str,
    space_id: Option<&str>,
    space_lead: bool,
    resolved_model: Option<&str>,
    effort: Option<&str>,
) -> AgentSummary {
    AgentSummary {
        id: id.to_owned(),
        name: name.to_owned(),
        emoji: String::new(),
        workspace: format!("/tmp/agents/{id}"),
        description: description.to_owned(),
        system_prompt: format!("You are {name}."),
        rules: None,
        tools: None,
        inbox_enabled: true,
        data_capable: false,
        claim_tags: None,
        temperament: None,
        owns: None,
        anti_jobs: None,
        oversight: None,
        proof_requirements: None,
        color: None,
        avatar: None,
        space_owner: None,
        space_id: space_id.map(str::to_owned),
        space_lead,
        team_role: None,
        model_tier: None,
        profile_id: None,
        model: None,
        effort: effort.map(str::to_owned),
        resolved_model: resolved_model.map(str::to_owned),
        model_source: resolved_model.map(|_| "default".to_owned()),
        mood: AgentMood::Idle,
        active_task: None,
        activity: None,
        pending_inbox_count: 0,
        pending_approval_count: 0,
        last_completed_at: None,
        last_outcome: None,
        last_outcome_at: None,
        health: ItemHealth::default(),
    }
}
