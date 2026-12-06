//! Offscreen visual snapshots of every reachable desktop surface.
//!
//! Usage: `cargo run --features visual-snapshot --example capture_ui -- [OUT_DIR]`
//!
//! Every scene is captured in light and dark (`<scene>_<light|dark>.png`); the core surfaces are
//! also captured at a smaller window (`<scene>_<light|dark>_small.png`). Each capture opens a
//! fresh window so view-local state (drawers, overlays, scroll) never leaks between scenes.
//! Scenes that need view-local state (drawers, overlays) are driven with simulated clicks at
//! fixed coordinates (optionally followed by more clicks and keystrokes); a click or keystroke
//! that changes nothing on screen is reported at the end.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, VisualTestAppContext, point, px, size,
};
use gpui_component::Root;
use rushdino_desktop::assets::RushAssets;
use serde_json::json;

use rushdino_desktop::models::{
    AgentMood, AgentSummary, AvailableModel, BotTask, BotTelegramStatus, BundledSpaceSpec, ChatMessage, ChatRole, CliModelEntry, CliProviderStatus, ConversationRun,
    ConversationState, ConversationSummary, HealthResponse, InputRequest,
    LocalCliSummary, ProviderProfileSummary, QuotaCredits, QuotaWindow, SpaceBotSummary, SpaceScreenSpec, SpaceView,
    SubscriptionMetrics, SystemCapabilitiesResponse, TeamMessage, ToolCall,
};
use rushdino_desktop::models::brain::{
    BrainChange, BrainData, BrainLoad, CalibrationSummary, DerivedRecord, DreamHealthDigest,
    GuidanceEffect, LearningAgendaItem, PinnedInstruction, ResearchBrief, ResearchSource,
    SimEntry, SkillProposal, SkillRecord, SkillUser, UndoState,
};
use rushdino_desktop::shell::RootShell;
use rushdino_desktop::client::{SavedServers, ServerKind, ServerProfile};
use rushdino_desktop::views::settings::snapshot::{self as settings_snapshot, SettingsFixture};
use rushdino_desktop::views::{
    channels::snapshot as channels_snapshot, chat::dev::snapshot as dev_snapshot,
    connect::snapshot as connect_snapshot, metrics::snapshot as metrics_snapshot,
    routines::snapshot as routines_snapshot, telegram::snapshot as telegram_snapshot,
    triggers::snapshot as triggers_snapshot,
};
use rushdino_desktop::state::{
    ActiveServerInfo, AppState, NavSection, ServerStatus, SettingsSectionKind,
};
use rushdino_desktop::theme::{self, AppearancePreference};
use rushdino_desktop::{dev_state, fonts, fonts::UI_FONT_FAMILY};

const LARGE: (f32, f32) = (1240.0, 820.0);
const TALL: (f32, f32) = (1240.0, 1200.0);
const SMALL: (f32, f32) = (960.0, 680.0);

/// A click point in window coordinates, given the window's width and height, so
/// right- and bottom-anchored controls stay hit. (Pages run to the window's top edge.)
type ClickAt = fn(f32, f32) -> (f32, f32);

/// The window point of a scene's click.
fn window_point(click: ClickAt, width: f32, height: f32) -> gpui::Point<gpui::Pixels> {
    let (x, y) = click(width, height);
    point(px(x), px(y))
}

/// Scenes whose steps must end where they started (a blocked key, or search opened, cleared
/// and hidden again), so no "no visible effect" warning for them.
const EXPECTED_NO_EFFECT: &[&str] = &["telegram_dialog_busy_escape", "brain_search_hidden"];

struct Scene {
    name: &'static str,
    setup: fn(&mut AppState),
    /// Also capture at [`SMALL`].
    small: bool,
    /// Simulated click that opens view-local UI (drawer, overlay) before the capture.
    click: Option<ClickAt>,
    /// Further clicks after the first, each settled before the next.
    more_clicks: &'static [ClickAt],
    /// Keystrokes sent last (`simulate_keystrokes` syntax, e.g. `"escape"`).
    keys: Option<&'static str>,
    /// Taller window than [`LARGE`], for a panel whose end is below the usual fold.
    tall: bool,
}

const fn scene(name: &'static str, setup: fn(&mut AppState), small: bool) -> Scene {
    Scene {
        name,
        setup,
        small,
        click: None,
        more_clicks: &[],
        keys: None,
        tall: false,
    }
}

const fn click_scene(name: &'static str, setup: fn(&mut AppState), click: ClickAt) -> Scene {
    Scene {
        name,
        setup,
        small: false,
        click: Some(click),
        more_clicks: &[],
        keys: None,
        tall: false,
    }
}

/// A scene driven by a first click, then `more_clicks` and optional `keys`.
const fn steps_scene(
    name: &'static str,
    setup: fn(&mut AppState),
    click: Option<ClickAt>,
    more_clicks: &'static [ClickAt],
    keys: Option<&'static str>,
) -> Scene {
    Scene {
        name,
        setup,
        small: false,
        click,
        more_clicks,
        keys,
        tall: false,
    }
}

fn scenes() -> Vec<Scene> {
    vec![
        // Home (chat): bot list, transcript, inspector, composer.
        scene("home", setup_home, true),
        scene("home_empty", setup_home_empty, false),
        scene("home_tools", setup_home_tools, false),
        scene("home_team_replies", setup_home_team_replies, false),
        scene("home_running", setup_home_running, false),
        scene("home_failed", setup_home_failed, false),
        scene("home_question", setup_home_question, false),
        scene("home_form", setup_home_form, false),
        scene("home_bot", setup_home_bot, false),
        scene("home_starting", setup_home_starting, false),
        scene("home_server_error", setup_home_server_error, false),
        scene("home_api_error", setup_home_api_error, false),
        scene("server_connect", setup_server_connect, false),
        scene("server_connect_waiting", setup_server_connect_waiting, false),
        // Developer mode: trace button, Developer section, trace browser, context details.
        scene("home_dev", setup_home_dev, false),
        scene("home_dev_running", setup_home_dev_running, false),
        Scene { tall: true, ..scene("home_dev_context", setup_home_dev_context, true) },
        Scene { tall: true, ..scene("home_dev_activity", setup_home_dev_activity, false) },
        Scene { tall: true, ..scene("home_dev_context_unmeasured", setup_home_dev_unmeasured, false) },
        Scene { tall: true, ..scene("home_dev_activity_error", setup_home_dev_activity_error, false) },
        scene("home_dev_trace", setup_home_dev_trace, true),
        scene("home_dev_trace_failures", setup_home_dev_trace_failures, false),
        scene("home_dev_trace_error", setup_home_dev_trace_error, false),
        scene("home_dev_context_details", setup_home_dev_context_details, false),
        scene("home_dev_context_raw", setup_home_dev_context_raw, false),
        scene("home_dev_context_missing", setup_home_dev_context_missing, false),
        // Sidebar search toggle (magnifier, left of "+").
        click_scene("home_search", setup_home, |_, _| (347.0, 23.0)),
        // Sidebar "+" opens the new-bot editor overlay.
        click_scene("home_bot_editor", setup_home, |_, _| (377.0, 23.0)),
        // Inspector close button (top right).
        click_scene("home_inspector_closed", setup_home, |w, _| (w - 36.0, 23.0)),
        // Inspector Work row opens that task's drawer on the Board.
        click_scene("home_work_board", setup_home, |w, _| (w - 160.0, 192.0)),
        // Inspector Setup "Model" select opens its popup menu.
        click_scene("home_setup_model", setup_home, |w, _| (w - 80.0, 680.0)),
        // Board: views sidebar, columns, drawer, empty, loading and error; the small window
        // scrolls sideways.
        scene("board", setup_board, true),
        scene("board_task", setup_board_task, true),
        scene("board_empty", setup_board_empty, false),
        scene("board_loading", setup_board_loading, false),
        scene("board_error", setup_board_error, false),
        // The sidebar hidden: the notch keeps Show sidebar and Search, the header names the view.
        scene("board_collapsed", setup_board_collapsed, true),
        scene("board_collapsed_task", setup_board_collapsed_task, false),
        // The sidebar button past the traffic lights hides it; ⌘\ hides it from the keyboard.
        click_scene("board_collapse_click", setup_board, |_, _| (106.0, 23.0)),
        steps_scene("board_collapse_key", setup_board, None, &[], Some("cmd-\\")),
        // Show sidebar in the notch brings it back; Search in the notch focuses Filter tasks.
        click_scene("board_expand_click", setup_board_collapsed, |_, _| (106.0, 23.0)),
        steps_scene("board_notch_search", setup_board_collapsed, Some(|_, _| (138.0, 23.0)), &[], Some("s s e")),
        // A bot view and a Space view (sidebar rows: All tasks, Bots, Spaces).
        click_scene("board_view_bot", setup_board, |_, _| (180.0, 229.0)),
        click_scene("board_view_space", setup_board, |_, _| (180.0, 364.0)),
        // Tab reaches the views, ↓ walks them and Enter chooses the focused one (Dino).
        steps_scene("board_keyboard_view", setup_board, None, &[], Some("tab tab down enter")),
        // Many bots: the views list scrolls.
        scene("board_many_bots", setup_board_many_bots, false),
        // A click on the scrim closes the drawer without opening the card under it.
        click_scene("board_task_scrim", setup_board_task, |_, _| (560.0, 200.0)),
        // Esc closes the drawer.
        steps_scene("board_task_escape", setup_board_task, None, &[], Some("escape")),
        // A search that matches nothing: every column says so.
        steps_scene("board_filter_none", setup_board, Some(|_, _| (450.0, 72.0)), &[], Some("z z z")),
        // Esc in search clears it and leaves it.
        steps_scene("board_search_escape", setup_board, Some(|_, _| (450.0, 72.0)), &[], Some("z z z escape")),
        // Brain: Memory list, inspector (docked and floating), History with Undo, Skills,
        // Knowledge, Learning, loading and error. Sidebar tabs sit at y 61/93/125/157; the
        // Memory rows used below are a pin (100), Guidance (210), a bot's (357) and a
        // project's memory with inline code (450).
        scene("brain", setup_brain, true),
        Scene { small: true, ..click_scene("brain_inspector", setup_brain, |_, _| (472.0, 100.0)) },
        Scene { small: true, ..click_scene("brain_record_inspector", setup_brain, |_, _| (472.0, 450.0)) },
        click_scene("brain_guidance_inspector", setup_brain, |_, _| (472.0, 210.0)),
        click_scene("brain_bot_inspector", setup_brain, |_, _| (472.0, 357.0)),
        // Esc closes the inspector. Search hides until wanted: its button atop the sidebar or
        // "/" opens it; Esc clears it, then hides it.
        steps_scene("brain_inspector_esc", setup_brain, Some(|_, _| (472.0, 450.0)), &[], Some("escape")),
        click_scene("brain_search_open", setup_brain, |_, _| (314.0, 23.0)),
        steps_scene("brain_search", setup_brain, None, &[], Some("/ b u n")),
        steps_scene("brain_search_cleared", setup_brain, None, &[], Some("/ b u n escape")),
        steps_scene("brain_search_hidden", setup_brain, None, &[], Some("/ b u n escape escape")),
        // The sidebar hidden: the notch keeps Show sidebar and Search, the header names the view.
        scene("brain_collapsed", setup_brain_collapsed, true),
        click_scene("brain_collapse_click", setup_brain, |_, _| (106.0, 23.0)),
        steps_scene("brain_collapse_key", setup_brain, None, &[], Some("cmd-\\")),
        click_scene("brain_expand_click", setup_brain_collapsed, |_, _| (106.0, 23.0)),
        steps_scene("brain_notch_search", setup_brain_collapsed, Some(|_, _| (138.0, 23.0)), &[], Some("b u n")),
        steps_scene("brain_collapsed_inspector", setup_brain_collapsed, Some(|_, _| (300.0, 450.0)), &[], None),
        // Every tab names itself in the collapsed header; Knowledge's notch has no Search.
        steps_scene("brain_collapsed_knowledge", setup_brain, Some(|_, _| (140.0, 93.0)), &[], Some("cmd-\\")),
        steps_scene("brain_collapsed_skills", setup_brain, Some(|_, _| (140.0, 125.0)), &[], Some("cmd-\\")),
        steps_scene("brain_collapsed_learning", setup_brain_learning, Some(|_, _| (140.0, 157.0)), &[|_, _| (458.0, 23.0)], Some("cmd-\\")),
        steps_scene("brain_collapsed_history", setup_brain, Some(|w, _| (w - 56.0, 23.0)), &[], Some("cmd-\\")),
        // A long code span in the quote wraps inside the inspector, docked and floating.
        Scene { small: true, ..click_scene("brain_long_code_inspector", setup_brain, |_, _| (472.0, 558.0)) },
        // A staged Guidance item: its row's marker, then its inspector's title.
        scene("brain_staged", setup_brain_learning, false),
        click_scene("brain_staged_inspector", setup_brain_learning, |_, _| (472.0, 100.0)),
        click_scene("brain_history", setup_brain, |w, _| (w - 56.0, 23.0)),
        click_scene("brain_history_undo_failed", setup_brain_undo_failed, |w, _| (w - 56.0, 23.0)),
        click_scene("brain_skills", setup_brain, |_, _| (140.0, 125.0)),
        click_scene("brain_knowledge", setup_brain, |_, _| (140.0, 93.0)),
        steps_scene("brain_skill_inspector", setup_brain, Some(|_, _| (140.0, 125.0)), &[|_, _| (536.0, 100.0)], None),
        steps_scene("brain_undo_menu", setup_brain, Some(|w, _| (w - 56.0, 23.0)), &[|w, _| (w - 56.0, 133.0)], None),
        scene("brain_loading", setup_brain_loading, false),
        scene("brain_error", setup_brain_error, false),
        steps_scene("brain_keyboard_tab", setup_brain, None, &[], Some("tab tab tab tab")),
        steps_scene("brain_keyboard_row", setup_brain, None, &[], Some("tab tab tab tab tab tab tab tab tab tab tab tab tab down down")),
        steps_scene("brain_skill_proposals", setup_brain_skill_proposals, Some(|_, _| (140.0, 125.0)), &[|_, _| (536.0, 100.0)], None),
        steps_scene("brain_learning_health", setup_brain_learning, Some(|_, _| (140.0, 157.0)), &[|_, _| (536.0, 238.0)], None),
        steps_scene("brain_learning_agenda", setup_brain_learning, Some(|_, _| (140.0, 157.0)), &[|_, _| (458.0, 23.0), |_, _| (536.0, 118.0)], None),
        steps_scene("brain_learning_research", setup_brain_learning, Some(|_, _| (140.0, 157.0)), &[|_, _| (534.0, 23.0), |_, _| (536.0, 148.0)], None),
        // Spaces catalog.
        scene("spaces", setup_spaces, true),
        // Header "Install from package" (right edge of the centred 960px column).
        click_scene("spaces_install", setup_spaces, |w, _| {
            ((w / 2.0 + 472.0).min(w - 32.0) - 78.0, 37.0)
        }),
        // "Query" on the first installed space card (Developer mode).
        click_scene("spaces_query", setup_spaces_query, |_, _| (310.0, 230.0)),
        // Space · Build (data seeded into `space_pages.build`; the panel is 480px on the right).
        scene("space_build", setup_space_build, true),
        scene("space_build_new", setup_space_build_new, true),
        scene("space_build_empty", setup_space_build_empty, false),
        scene("space_build_review", setup_space_build_review, false),
        scene("space_build_loading", setup_space_build_loading, false),
        scene("space_build_error", setup_space_build_error, false),
        scene("space_build_gate_install", setup_space_build_not_installed, false),
        scene("space_build_gate_off", setup_space_build_off, false),
        // Space · Research (data seeded into `space_pages.research`).
        scene("space_research", setup_space_research, true),
        scene("space_research_empty", setup_space_research_empty, false),
        scene("space_research_no_experiment", setup_space_research_no_experiment, false),
        scene("space_research_loading", setup_space_research_loading, false),
        scene("space_research_error", setup_space_research_error, false),
        scene("space_research_form", setup_space_research_form, false),
        scene("space_research_compare", setup_space_research_compare, false),
        scene("space_research_literature", setup_space_research_literature, false),
        scene("space_research_compute", setup_space_research_compute, false),
        scene("space_research_gate_install", setup_space_research_not_installed, false),
        scene("space_research_gate_off", setup_space_research_off, false),
        scene("space_office", setup_space_office, true),
        scene("space_office_home", setup_space_office_home, true),
        scene("space_office_empty", setup_space_office_empty, false),
        scene("space_office_table", setup_space_office_table, false),
        scene("space_office_slash", setup_space_office_slash, false),
        scene("space_office_board", setup_space_office_board, false),
        scene("space_office_trash", setup_space_office_trash, false),
        scene("space_office_loading", setup_space_office_loading, false),
        scene("space_office_error", setup_space_office_error, false),
        scene("space_office_gate_install", setup_space_office_not_installed, false),
        scene("space_office_gate_off", setup_space_office_off, false),
        scene("space_design", setup_space_design, true),
        scene("space_design_layer", setup_space_design_layer, false),
        click_scene("space_design_files_menu", setup_space_design, |_, _| (110.0, 13.0)),
        click_scene("space_design_zoom_menu", setup_space_design, |w, _| (w - 40.0, 69.0)),
        // A frame's name selects it; a layer row selects the layer; a page row shows that page.
        click_scene("space_design_click_label", setup_space_design, |_, _| (364.0, 477.0)),
        click_scene("space_design_click_layer", setup_space_design, |_, _| (143.0, 681.0)),
        click_scene("space_design_click_page", setup_space_design, |_, _| (84.0, 160.0)),
        // A click on the canvas outside the frames clears the selection.
        click_scene("space_design_click_canvas", setup_space_design, |_, _| (320.0, 300.0)),
        // A click outside the open zoom menu closes it.
        steps_scene("space_design_menu_outside", setup_space_design, Some(|w, _| (w - 40.0, 69.0)), &[|_, _| (600.0, 700.0)], None),
        scene("space_design_mobile", setup_space_design_mobile, false),
        scene("space_design_working", setup_space_design_working, false),
        scene("space_design_notices", setup_space_design_notices, false),
        scene("space_design_no_frames", setup_space_design_no_frames, false),
        scene("space_design_folder_error", setup_space_design_folder_error, false),
        scene("space_design_empty", setup_space_design_empty, false),
        scene("space_design_register_error", setup_space_design_register_error, false),
        scene("space_design_loading", setup_space_design_loading, false),
        scene("space_design_error", setup_space_design_error, false),
        scene("space_design_file_error", setup_space_design_file_error, false),
        scene("space_design_gate_install", setup_space_design_not_installed, false),
        scene("space_design_gate_off", setup_space_design_off, false),
        click_scene("space_research_add_project", setup_space_research, |_, _| (48.0 + 288.0 - 22.0, 46.0 + 8.0 + 14.0)),
        click_scene("space_build_changes", setup_space_build, |w, _| (w - 480.0 + 140.0, 23.0)),
        click_scene("space_build_files", setup_space_build, |w, _| (w - 480.0 + 220.0, 23.0)),
        click_scene("space_build_processes", setup_space_build, |w, _| (w - 480.0 + 300.0, 23.0)),
        // "Choose a folder to work in" on the new session screen.
        click_scene("space_build_dialog", setup_space_build_new, |w, _| {
            (48.0 + 268.0 + (w - 48.0 - 268.0) / 2.0, 291.0)
        }),
        click_scene("space_build_view_menu", setup_space_build, |_, _| (48.0 + 268.0 - 22.0, 23.0)),
        // Bot Info dialogs: Telegram (Connect) and routines (Create a routine).
        click_scene("telegram_dialog_connect", setup_telegram_disconnected, TELEGRAM_CONNECT),
        click_scene("telegram_dialog_pairing", setup_telegram_pairing, TELEGRAM_CONNECT),
        click_scene("telegram_dialog_connected", setup_telegram_connected, TELEGRAM_CONNECT),
        // A request in flight: Escape must not close the dialog.
        steps_scene("telegram_dialog_busy_escape", setup_telegram_busy, Some(TELEGRAM_CONNECT), &[], Some("escape")),
        click_scene("telegram_dialog_load_error", setup_telegram_load_error, TELEGRAM_CONNECT),
        steps_scene("telegram_dialog_disconnect_confirm", setup_telegram_connected, Some(TELEGRAM_CONNECT), &[TELEGRAM_DISCONNECT], None),
        Scene { small: true, ..click_scene("telegram_dialog_pairing_small", setup_telegram_pairing, TELEGRAM_CONNECT) },
        // Enter right after opening, empty field: validates in place, dialog stays open.
        steps_scene("telegram_dialog_enter_empty", setup_telegram_disconnected, Some(TELEGRAM_CONNECT), &[], Some("enter")),
        steps_scene("telegram_dialog_escape", setup_telegram_pairing, Some(TELEGRAM_CONNECT), &[], Some("escape")),
        click_scene("routines_dialog_list", setup_routines_list, CREATE_ROUTINE),
        click_scene("routines_dialog_form", setup_routines_form, CREATE_ROUTINE),
        click_scene("routines_dialog_empty", setup_routines_empty, CREATE_ROUTINE),
        click_scene("routines_dialog_edit", setup_routines_edit, CREATE_ROUTINE),
        Scene { small: true, ..click_scene("routines_dialog_form_small", setup_routines_form, CREATE_ROUTINE) },
        click_scene("triggers_dialog_list", setup_triggers_list, MANAGE_TRIGGERS),
        click_scene("triggers_dialog_form", setup_triggers_form, MANAGE_TRIGGERS),
        // Channels: the chosen chat's review beside its bots, people and notes; the small
        // window stacks the panel under the chat.
        scene("channels_active", setup_channels_active, true),
        scene("channels_pending_group", setup_channels, true),
        scene("channels_empty_sections", setup_channels_empty_sections, false),
        scene("channels_section_errors", setup_channels_section_errors, false),
        scene("channels_detail_loading", setup_channels_detail_loading, false),
        scene("channels_empty", setup_channels_empty, false),
        scene("channels_error", setup_channels_error, false),
        click_scene("channels_state_menu", setup_channels, CHANNEL_STATE_MENU),
        steps_scene("channels_confirm_block", setup_channels, Some(CHANNEL_STATE_MENU), &[CHANNEL_STATE_BLOCKED], None),
        steps_scene("channels_confirm_block_escape", setup_channels, Some(CHANNEL_STATE_MENU), &[CHANNEL_STATE_BLOCKED], Some("escape")),
        steps_scene("channels_keyboard_down", setup_channels, Some(CHANNEL_FIRST_ROW), &[], Some("down")),
        // A task started from the chat opens its drawer on the Board.
        click_scene("channels_task_opens_board", setup_channels_active, CHANNEL_FIRST_TASK),
        // Settings.
        scene("settings_general", setup_settings_general, true),
        scene("settings_providers", setup_settings_providers, true),
        scene("settings_general_devmode", setup_settings_general_devmode, true),
        scene("settings_general_devmode_end", setup_settings_general_devmode_end, true),
        scene("settings_general_connectors_error", setup_settings_general_connectors_error, false),
        scene("settings_metrics", setup_metrics, true),
        scene("settings_metrics_sparse", setup_metrics_sparse, false),
        scene("settings_metrics_empty", setup_metrics_empty, false),
        scene("settings_metrics_error", setup_metrics_error, false),
        scene("settings_metrics_refresh_error", setup_metrics_refresh_error, false),
        steps_scene("settings_metrics_keyboard_24h", setup_metrics, Some(METRICS_RANGE_7D), &[], Some("left")),
        scene("settings_metrics_tools", setup_metrics_tools, true),
        scene("settings_metrics_tools_filtered_error", setup_metrics_tools_error, false),
        scene("settings_metrics_cache", setup_metrics_cache, true),
        scene("settings_metrics_breakdown", setup_metrics_breakdown, true),
        scene("settings_metrics_breakdown_empty", setup_metrics_breakdown_empty, false),
        scene("settings_metrics_compare", setup_metrics_compare, true),
        scene("settings_metrics_compare_prompt", setup_metrics_compare_prompt, false),
        scene("settings_metrics_bottlenecks", setup_metrics_bottlenecks, true),
        scene("settings_metrics_bottlenecks_error", setup_metrics_bottlenecks_error, false),
        scene("settings_metrics_devmode_off", setup_metrics_devmode_off, false),
    ]
}

fn main() {
    // Never write the operator's dev session state from a snapshot run.
    // SAFETY: single-threaded at this point; no other thread reads the environment yet.
    unsafe { std::env::remove_var(dev_state::DEV_STATE_ENV) };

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
        Arc::new(RushAssets),
    );

    let app_state = cx.update(|app| {
        fonts::register_fonts(app).expect("register fonts");
        gpui_component::init(app);
        theme::init_theme(app);
        // Paint where the macOS traffic lights sit, so a header under them shows.
        app.set_global(rushdino_desktop::shell::TrafficLightsGuide);
        // The app's shortcuts (⌘\ toggles the page sidebar), as the menu bar binds them.
        app.bind_keys(rushdino_desktop::app_menu::key_bindings());
        app.new(|_| {
            let mut state = AppState::new_idle();
            apply_base_fixture(&mut state);
            state
        })
    });

    if std::env::args().nth(2).is_none_or(|only| "space_design".starts_with(&only) || only.starts_with("space_design")) {
        render_design_images(&mut cx);
    }

    let mut saved = Vec::new();
    let mut ineffective_clicks = Vec::new();
    for (mode, pref) in [
        ("light", AppearancePreference::Light),
        ("dark", AppearancePreference::Dark),
    ] {
        for scene in scenes() {
            // Optional second argument: capture only scenes whose name starts with it.
            if let Some(only) = std::env::args().nth(2)
                && !scene.name.starts_with(&only)
            {
                continue;
            }
            let mut sizes = vec![(if scene.tall { TALL } else { LARGE }, "")];
            if scene.small {
                sizes.push((SMALL, "_small"));
            }
            for (dims, suffix) in sizes {
                let file = format!("{}_{mode}{suffix}.png", scene.name);
                let effective = capture_scene(
                    &mut cx,
                    &app_state,
                    &scene,
                    pref,
                    dims,
                    &out_dir.join(&file),
                );
                if !effective && !EXPECTED_NO_EFFECT.contains(&scene.name) {
                    ineffective_clicks.push(file.clone());
                }
                saved.push(file);
            }
        }
    }

    println!(
        "Saved {} GPUI visual snapshots to {} (font={UI_FONT_FAMILY})",
        saved.len(),
        out_dir.display()
    );
    if !ineffective_clicks.is_empty() {
        eprintln!(
            "WARNING: click had no visible effect (coordinates likely stale) for: {}",
            ineffective_clicks.join(", ")
        );
    }
}

/// Resets the fixture, applies the scene, opens a fresh window and saves one capture.
/// Returns false when the scene's click left the screen unchanged.
fn capture_scene(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    scene: &Scene,
    pref: AppearancePreference,
    (width, height): (f32, f32),
    path: &Path,
) -> bool {
    cx.update(|app| {
        app_state.update(app, |s, cx| {
            apply_base_fixture(s);
            (scene.setup)(s);
            s.set_appearance(pref, None, cx);
            cx.notify();
        });
    });

    let window: AnyWindowHandle = cx
        .open_offscreen_window(size(px(width), px(height)), |window, app| {
            let shell = app.new(|cx| RootShell::new(app_state.clone(), window, cx));
            app.new(|cx| Root::new(shell, window, cx))
        })
        .expect("open offscreen RushDino window")
        .into();

    settle(cx);
    let mut effective = true;
    if let Some(click) = scene.click {
        let before = cx
            .capture_screenshot(window)
            .expect("Metal offscreen capture_screenshot");
        let at = window_point(click, width, height);
        cx.simulate_mouse_move(window, at, None, Modifiers::default());
        cx.simulate_click(window, at, Modifiers::default());
        // Park the pointer in a corner so the capture shows no hover state on the target.
        cx.simulate_mouse_move(
            window,
            point(px(width - 2.0), px(height - 2.0)),
            None,
            Modifiers::default(),
        );
        settle(cx);
        let after = cx
            .capture_screenshot(window)
            .expect("Metal offscreen capture_screenshot");
        effective = before.as_raw() != after.as_raw();
    }
    for click in scene.more_clicks {
        let at = window_point(*click, width, height);
        cx.simulate_mouse_move(window, at, None, Modifiers::default());
        cx.simulate_click(window, at, Modifiers::default());
        cx.simulate_mouse_move(
            window,
            point(px(width - 2.0), px(height - 2.0)),
            None,
            Modifiers::default(),
        );
        settle(cx);
    }
    if let Some(keys) = scene.keys {
        let before = cx
            .capture_screenshot(window)
            .expect("Metal offscreen capture_screenshot");
        press_keys(cx, window, keys);
        settle(cx);
        let after = cx
            .capture_screenshot(window)
            .expect("Metal offscreen capture_screenshot");
        effective &= before.as_raw() != after.as_raw();
    }

    let image = cx
        .capture_screenshot(window)
        .expect("Metal offscreen capture_screenshot");
    image.save(path).expect("save screenshot png");
    println!("captured {}", path.display());

    cx.update_window(window, |_, window, _| window.remove_window())
        .expect("close offscreen window");
    cx.run_until_parked();
    effective
}

/// Presses each key down then up, as a keyboard does: GPUI clicks a focused control on the
/// Enter or Space key-up, which `simulate_keystrokes` never sends.
fn press_keys(cx: &mut VisualTestAppContext, window: AnyWindowHandle, keys: &'static str) {
    for text in keys.split_whitespace() {
        let keystroke =
            gpui::Keystroke::parse(text).unwrap_or_else(|_| panic!("Invalid keystroke: {text}"));
        cx.dispatch_keystroke(window, keystroke.clone());
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }), cx);
        })
        .ok();
    }
    cx.run_until_parked();
}

fn settle(cx: &mut VisualTestAppContext) {
    for _ in 0..4 {
        cx.update(|app| app.refresh_windows());
        cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------------------------
// Scene setups (applied on top of the base fixture)
// ---------------------------------------------------------------------------------------------

fn setup_home(_: &mut AppState) {}

fn dev_trace() -> serde_json::Value {
    let span = |id: &str, parent: Option<&str>, kind: &str, name: &str, status: &str, start: &str, ms: Option<i64>| {
        json!({ "spanId": id, "traceId": "trace-7f3a9c2e41", "parentSpanId": parent, "kind": kind, "name": name,
            "status": status, "conversationId": "desktop", "agentId": "main", "startedAt": start, "durationMs": ms,
            "endedAt": ms.map(|_| "2026-11-29T18:02:29Z") })
    };
    let mut root = span("root", None, "turn", "chat turn", "error", "2026-11-29T18:02:00Z", Some(29_400));
    root["provider"] = json!("openai");
    root["model"] = json!("gpt-6.2-sol");
    root["attributes"] = json!({ "causedBySpanId": "tool2" });
    root["failureClass"] = json!("tool_failed");
    let mut llm = span("llm1", Some("root"), "llm_call", "chat", "ok", "2026-11-29T18:02:00Z", Some(6_200));
    for (k, v) in [("provider", json!("openai")), ("model", json!("gpt-6.2-sol")), ("authMethod", json!("subscription")),
        ("promptTokens", json!(182_400)), ("completionTokens", json!(1_240)), ("cacheReadTokens", json!(151_000)),
        ("cacheWriteTokens", json!(2_100)), ("costMicroUsd", json!(41_250)),
        ("inputExcerpt", json!("User: thử kiểm tra lại xem")), ("outputExcerpt", json!("Calling shell: git worktree list")),
        ("attributes", json!({ "purpose": "chat", "breakdownScaled": true, "promptBreakdown": {
            "l1Static": 9_800, "l2Slow": 14_200, "l3Fast": 2_400, "toolDefinitions": { "total": 31_000 },
            "history": 96_000, "ephemeralContext": 3_000, "toolResults": 25_000, "unattributed": 1_000 } }))] {
        llm[k] = v;
    }
    let mut llm2 = span("llm2", Some("root"), "llm_call", "tool loop", "ok", "2026-11-29T18:02:12Z", Some(3_100));
    llm2["promptTokens"] = json!(184_100);
    llm2["completionTokens"] = json!(310);
    let mut tool2 = span("tool2", Some("root"), "tool_call", "shell", "error", "2026-11-29T18:02:16Z", Some(12_800));
    tool2["failureClass"] = json!("exit_status");
    tool2["outputExcerpt"] = json!("fatal: '3e8379' is not a working tree");
    json!({ "traceId": "trace-7f3a9c2e41", "spans": [
        root, llm,
        span("tool1", Some("root"), "tool_call", "shell", "ok", "2026-11-29T18:02:06Z", Some(5_400)),
        span("proc1", Some("tool1"), "process", "git worktree list", "ok", "2026-11-29T18:02:06Z", Some(380)),
        llm2, tool2,
        span("proc2", Some("tool2"), "process", "git worktree remove", "error", "2026-11-29T18:02:16Z", Some(12_600))
    ] })
}

fn setup_home_dev_with(state: &mut AppState, fixture: serde_json::Value) {
    state.developer_mode = true;
    // An empty Work list keeps the Developer section on screen.
    if fixture.get("expand").is_some() {
        state.bot_tasks.clear();
        state.attention_items.clear();
    }
    for m in Arc::make_mut(&mut state.messages)
        .iter_mut()
        .filter(|m| m.role == ChatRole::Assistant)
    {
        m.trace_id = Some("trace-7f3a9c2e41".to_owned());
    }
    if let Some(cs) = state.conversation_state.as_mut() {
        cs.latest_metrics = serde_json::from_value(json!({ "provider": "openai", "model": "gpt-6.2-sol",
            "promptTokens": 182_400, "completionTokens": 1_240, "cacheReadTokens": 120_000, "contextTokens": 183_640, "limitTokens": 222_000,
            "inputCost": 0.04, "outputCost": 0.001, "totalCost": 0.041, "measuredAt": "2026-11-29T18:02:30Z" }))
        .ok();
    }
    let mut f = json!({ "trace": dev_trace(), "traces": { "total": 3, "items": [
        { "traceId": "trace-7f3a9c2e41", "kind": "turn", "name": "chat turn", "status": "error", "failureClass": "tool_failed",
          "costMicroUsd": 52_000, "durationMs": 29_400, "startedAt": "2026-11-29T18:02:00Z", "spanCount": 7 },
        { "traceId": "trace-11b0", "kind": "turn", "name": "chat turn", "status": "ok",
          "costMicroUsd": 18_400, "durationMs": 8_100, "startedAt": "2026-11-29T18:00:00Z", "spanCount": 4 },
        { "traceId": "trace-0c9d", "kind": "routine", "name": "daily digest", "status": "running",
          "costMicroUsd": 0, "startedAt": "2026-11-29T17:58:00Z", "spanCount": 2 }
    ] } });
    for (k, v) in fixture.as_object().cloned().unwrap_or_default() {
        f[k] = v;
    }
    dev_snapshot::set(Some(f));
}

fn setup_home_dev(state: &mut AppState) {
    setup_home_dev_with(state, json!({}));
}

/// The trace button on user messages and on the running turn.
fn setup_home_dev_running(state: &mut AppState) {
    setup_home_dev_with(state, json!({}));
    for m in Arc::make_mut(&mut state.messages)
        .iter_mut()
        .filter(|m| m.role == ChatRole::User)
    {
        m.trace_id = Some("trace-11b0".to_owned());
    }
    set_run(state, ConversationRun { trace_id: Some("trace-0c9d".to_owned()), ..run("running", None, Some("shell")) });
}

fn setup_home_dev_context(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["context"], "host": { "cpuUsagePercent": 23.4,
        "memoryUsedBytes": 13_421_772_800u64, "memoryTotalBytes": 34_359_738_368u64, "swapUsedBytes": 1_073_741_824u64,
        "swapTotalBytes": 4_294_967_296u64, "uptimeSecs": 302_460 } }));
}

/// No metrics yet, and Activity Monitor's first read failed.
fn setup_home_dev_unmeasured(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["context"] }));
    if let Some(cs) = state.conversation_state.as_mut() {
        cs.latest_metrics = None;
    }
}

fn setup_home_dev_activity(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["activity"], "host": { "cpuUsagePercent": 23.4,
        "memoryUsedBytes": 13_421_772_800u64, "memoryTotalBytes": 34_359_738_368u64, "swapUsedBytes": 1_073_741_824u64,
        "swapTotalBytes": 4_294_967_296u64, "uptimeSecs": 302_460 } }));
}

fn setup_home_dev_activity_error(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["activity"], "hostError": "HTTP 503",
        "host": { "cpuUsagePercent": 12.0, "memoryUsedBytes": 8_589_934_592u64, "memoryTotalBytes": 17_179_869_184u64, "uptimeSecs": 4_000 } }));
}

fn setup_home_dev_trace(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "openTrace": "trace-7f3a9c2e41" }));
}

fn setup_home_dev_trace_failures(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "openTrace": "trace-7f3a9c2e41", "traceFilter": "Failures" }));
}

fn setup_home_dev_trace_error(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "openTrace": "x", "trace": null, "traceError": "Server returned HTTP 404: trace x not found" }));
}

fn context_snapshot() -> serde_json::Value {
    json!({ "sections": [
        { "label": "System prompt", "content": "You are Dino, the lead of a small team of bots.\n\nKeep replies short.", "truncated": false },
        { "label": "Messages", "content": "User\n\nkhông cần care đâu, cứ dọn đi\n\nAssistant\n\nXóa được rồi anh.\n{\"tool\":\"shell\",\"ok\":true}\n\nUser\n\nthử kiểm tra lại xem", "truncated": true }
    ] })
}

fn setup_home_dev_context_details(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["context"], "openContext": true, "snapshot": context_snapshot(), "contextSection": 4 }));
}

fn setup_home_dev_context_raw(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["context"], "openContext": true, "snapshot": context_snapshot(),
        "contextSection": 4, "contextRaw": true }));
}

fn setup_home_dev_context_missing(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "expand": ["context"], "openContext": true, "snapshot": null }));
}

fn setup_home_empty(state: &mut AppState) {
    Arc::make_mut(&mut state.messages).clear();
}

fn setup_home_tools(state: &mut AppState) {
    state.messages = Arc::new(vec![
        message(
            "t1",
            ChatRole::User,
            "Check whether the migration lock is still held and ask Reviewer to look at it.",
            "2026-11-29T18:00:00Z",
        ),
        ChatMessage {
            thinking: Some(
                "The lock lives in the schema_migrations table. I should read it before messaging Reviewer."
                    .to_owned(),
            ),
            tool_calls: Some(vec![ToolCall {
                id: "call-1".to_owned(),
                name: "shell".to_owned(),
                arguments: json!({ "command": "rushdino db status --locks" }),
            }]),
            ..message("t2", ChatRole::Assistant, "", "2026-11-29T18:00:05Z")
        },
        message(
            "t3",
            ChatRole::Tool,
            "lock: held by session 3e8379 since 17:41",
            "2026-11-29T18:00:07Z",
        ),
        message(
            "t4",
            ChatRole::Assistant,
            "The migration lock is still held by session `3e8379`. I've asked **Reviewer** to confirm before we release it.",
            "2026-11-29T18:00:10Z",
        ),
    ]);
    state.team_activity = vec![team_message(
        "n1",
        "main",
        "reviewer",
        "Please confirm the migration lock can be released.",
        "2026-11-29T18:00:09Z",
        "delivered",
    )];
    // `main` is excluded from agent-to-agent dispatches; use a bot as the sender instead.
    state.team_activity.push(team_message(
        "n2",
        "architect",
        "reviewer",
        "Schema sign-off is ready for review.",
        "2026-11-29T18:00:11Z",
        "delivered",
    ));
}

/// Bots' replies that woke Dino read as "Message from …" notes, never as the operator's words.
fn setup_home_team_replies(state: &mut AppState) {
    state.messages = Arc::new(vec![
        message(
            "r1",
            ChatRole::User,
            "Ask Architect, Reviewer and Builder to cross-check the lint refactor. Review only.",
            "2026-12-04T22:40:00Z",
        ),
        message(
            "r2",
            ChatRole::Assistant,
            "Asked Architect, Reviewer and Builder to cross-check architecture, diff risk and lint/test.",
            "2026-12-04T22:40:05Z",
        ),
        message(
            "r3",
            ChatRole::User,
            "[Started by agent architect, not the user]\n\nIncoming team message from `architect`.\nFrom: architect\nKind: deliverable\n\nMessage:\nThe dependency rule only reads top-level keys.",
            "2026-12-04T22:52:00Z",
        ),
        message(
            "r4",
            ChatRole::Assistant,
            "Architect found one high issue: the dependency rule only reads top-level `[dependencies]` keys, so renamed or target-specific dependencies slip through.",
            "2026-12-04T22:52:20Z",
        ),
        message(
            "r5",
            ChatRole::User,
            "[Started by agent team, not the user]\n\nIncoming team updates (2 deliverables).\n\n### Message from `reviewer`\nFrom: reviewer\n\nTwo risks.\n\n### Message from `builder`\nFrom: builder\n\nLint and tests pass.",
            "2026-12-04T22:58:00Z",
        ),
        message(
            "r6",
            ChatRole::Assistant,
            "Reviewer flagged two risks in route checks; Builder ran lint and tests, all green.",
            "2026-12-04T22:58:30Z",
        ),
    ]);
    state.team_activity = ["architect", "reviewer", "builder"]
        .into_iter()
        .map(|to| {
            team_message(
                &format!("d-{to}"),
                "main",
                to,
                "Cross-check the lint refactor. Review only.",
                "2026-12-04T22:40:04Z",
                "delivered",
            )
        })
        .collect();
}

fn short_transcript(state: &mut AppState) {
    Arc::make_mut(&mut state.messages).truncate(2);
}

fn setup_home_running(state: &mut AppState) {
    short_transcript(state);
    set_run(state, run("running", None, Some("shell")));
}

fn setup_home_failed(state: &mut AppState) {
    short_transcript(state);
    set_run(
        state,
        run(
            "failed",
            Some("Provider returned 529: overloaded. Try again in a moment."),
            None,
        ),
    );
}

fn setup_home_question(state: &mut AppState) {
    short_transcript(state);
    set_run(state, run("awaiting_input", None, None));
    set_requests(
        state,
        json!({
            "requestId": "req-question",
            "conversationId": "desktop",
            "runId": "run-1",
            "payload": {
                "spec": {
                    "kind": "question",
                    "version": 1,
                    "title": "Which session should I clean up first?",
                    "fields": [{
                        "name": "session",
                        "label": "Session",
                        "type": "select",
                        "required": true,
                        "options": [
                            { "label": "RushDino-bots (3e8379)", "value": "3e8379" },
                            { "label": "RushDino-selfdev (de84b4)", "value": "de84b4" },
                            { "label": "Both", "value": "both" }
                        ]
                    }]
                }
            },
            "createdAt": "2026-11-29T18:02:00Z"
        }),
    );
}

fn setup_home_form(state: &mut AppState) {
    short_transcript(state);
    set_run(state, run("awaiting_input", None, None));
    set_requests(
        state,
        json!({
            "requestId": "req-form",
            "conversationId": "desktop",
            "runId": "run-1",
            "payload": {
                "spec": {
                    "kind": "form",
                    "version": 1,
                    "title": "Archive details",
                    "description": "Dino needs a few details before archiving the sessions.",
                    "submitLabel": "Archive sessions",
                    "cancelLabel": "Skip",
                    "fields": [
                        {
                            "name": "note",
                            "label": "Archive note",
                            "type": "text",
                            "required": true,
                            "placeholder": "Why are these sessions stopping?"
                        },
                        {
                            "name": "details",
                            "label": "Details",
                            "type": "textarea",
                            "placeholder": "Anything the team should know"
                        },
                        {
                            "name": "status",
                            "label": "Mark as",
                            "type": "select",
                            "options": [
                                { "label": "Blocked", "value": "blocked" },
                                { "label": "Done", "value": "done" }
                            ],
                            "defaultValue": "blocked"
                        },
                        {
                            "name": "keep_branch",
                            "label": "Keep the branch",
                            "type": "boolean",
                            "defaultValue": true
                        }
                    ]
                }
            },
            "createdAt": "2026-11-29T18:02:00Z"
        }),
    );
}

fn setup_home_bot(state: &mut AppState) {
    state.active_bot_id = Some("architect".to_owned());
    state.direct_bot_messages = vec![
        team_message(
            "d1",
            "operator",
            "architect",
            "Where are we on the schema sign-off?",
            "2026-11-29T17:40:00Z",
            "delivered",
        ),
        team_message(
            "d2",
            "architect",
            "operator",
            "The Web task remains blocked on schema sign-off. I've drafted the migration and need Reviewer to confirm the lock order.",
            "2026-11-29T17:41:00Z",
            "delivered",
        ),
        team_message(
            "d3",
            "architect",
            "reviewer",
            "Please review the lock order in the draft migration.",
            "2026-11-29T17:42:00Z",
            "delivered",
        ),
        team_message(
            "d4",
            "main",
            "architect",
            "Ping me when Reviewer replies.",
            "2026-11-29T17:45:00Z",
            "processing",
        ),
    ];
}

fn setup_home_starting(state: &mut AppState) {
    state.server_status = ServerStatus::Starting;
    state.feed_connected = false;
}

fn setup_home_server_error(state: &mut AppState) {
    state.server_status = ServerStatus::Error(
        "Local server exited: address 127.0.0.1:4100 already in use".to_owned(),
    );
    state.feed_connected = false;
}

fn setup_home_api_error(state: &mut AppState) {
    state.last_error = Some("Couldn't load conversations. The server timed out.".to_owned());
}

fn setup_server_connect(state: &mut AppState) {
    state.server_status = ServerStatus::Unconfigured;
    state.local_binary_available = true;
    state.saved_servers = SavedServers {
        active_profile_id: None,
        profiles: vec![
            ServerProfile {
                id: "remote-1".to_owned(),
                name: "Railway Studio".to_owned(),
                kind: ServerKind::Remote,
                api_url: Some("https://rushdino-cloud.tailnet.ts.net".to_owned()),
                last_connected_at: None,
            },
            ServerProfile {
                id: "local".to_owned(),
                name: "This computer".to_owned(),
                kind: ServerKind::Local,
                api_url: None,
                last_connected_at: None,
            },
        ],
    };
}

fn setup_server_connect_waiting(state: &mut AppState) {
    setup_server_connect(state);
    connect_snapshot::set_waiting(Some((
        "https://rushdino-cloud.tailnet.ts.net".to_owned(),
        "K7M-9P2".to_owned(),
    )));
}

/// The Board with more bots than the filter menu shows at once.
fn setup_board_many_bots(state: &mut AppState) {
    setup_board(state);
    for (id, name) in [("scout", "Scout"), ("tester", "Tester"), ("writer", "Writer"), ("designer", "Designer"), ("experimenter", "Experimenter")] {
        state.agents.push(fixture_agent(id, name, "", None, false, None, None));
    }
}

fn setup_board(state: &mut AppState) {
    state.active_section = NavSection::Board;
    let task = |id: &str, title: &str, status: &str, priority: &str, agent: Option<&str>, position: i64| BotTask {
        id: id.to_owned(),
        title: title.to_owned(),
        status: status.to_owned(),
        priority: priority.to_owned(),
        assigned_agent: agent.map(str::to_owned),
        position,
        created_by: "main".to_owned(),
        created_at: "2026-11-29T16:05:00Z".to_owned(),
        updated_at: "2026-11-29T18:00:00Z".to_owned(),
        ..Default::default()
    };
    // Done at 09:41 today in the local zone, so its card shows the same time on every run.
    let done_today = chrono::Local::now()
        .date_naive()
        .and_hms_opt(9, 41, 0)
        .and_then(|at| at.and_local_timezone(chrono::Local).single())
        .expect("09:41 today exists locally")
        .to_rfc3339();
    state.bot_tasks = vec![
        BotTask {
            description: "Dark mode for the Board columns and drawer, matching the mock.".to_owned(),
            expected_proof: Some("https://github.com/rushdino/rushdino/pull/493".to_owned()),
            labels: vec!["desktop".to_owned(), "build:3e8379".to_owned()],
            ..task("b1", "Dark mode for Board", "backlog", "medium", Some("main"), 0)
        },
        BotTask {
            description: "Write the steps for installing a Space from a package folder or git URL.".to_owned(),
            labels: vec!["docs".to_owned(), "office:p-install".to_owned()],
            ..task("b2", "Write docs for installing a Space from a package", "backlog", "low", Some("linh-nguyen"), 1)
        },
        task("b3", "Plan Q1 roadmap", "backlog", "high", None, 2),
        BotTask {
            description: "Retry with backoff after a 503, then switch to the fallback model and record which one answered.".to_owned(),
            labels: vec!["build:3e8379".to_owned()],
            ..task("p1", "Retry provider after 503", "in_progress", "urgent", Some("builder"), 0)
        },
        BotTask {
            labels: vec!["release".to_owned()],
            ..task("p2", "Draft release notes 0.9.2", "in_progress", "medium", Some("linh-nguyen"), 1)
        },
        BotTask {
            description: "The send button stays enabled during upload, and ⌘↵ sends twice while the IME is composing.".to_owned(),
            expected_proof: Some("https://github.com/rushdino/rushdino/pull/482".to_owned()),
            labels: vec!["web".to_owned(), "build:de84b4".to_owned(), "build-thread:ime".to_owned()],
            ..task("r1", "Fix 2 bugs from the PR #482 review", "review", "high", Some("reviewer"), 0)
        },
        BotTask {
            description: "Needs the operator to confirm the lock order before it runs.".to_owned(),
            expected_proof: Some("Migration dry run passes".to_owned()),
            ..task("k1", "Migrate bots to SQLite", "blocked", "high", Some("architect"), 0)
        },
        BotTask {
            completed_at: Some(done_today),
            expected_proof: Some("https://github.com/rushdino/rushdino/pull/474".to_owned()),
            labels: vec!["build:3e8379".to_owned()],
            ..task("d1", "Fix SSE reconnect cursor", "done", "medium", Some("builder"), 0)
        },
        BotTask {
            completed_at: Some("2026-11-29T17:20:00Z".to_owned()),
            created_by: "operator".to_owned(),
            ..task("d2", "Review PR #482", "done", "low", Some("reviewer"), 1)
        },
    ];
}

fn setup_board_collapsed(state: &mut AppState) {
    setup_board(state);
    state.page_sidebars.toggle(NavSection::Board);
}

fn setup_board_collapsed_task(state: &mut AppState) {
    setup_board_collapsed(state);
    state.board_task_id = Some("r1".to_owned());
}

fn setup_board_task(state: &mut AppState) {
    setup_board(state);
    state.board_task_id = Some("r1".to_owned());
}

fn setup_board_empty(state: &mut AppState) {
    setup_board(state);
    state.bot_tasks.clear();
}

fn setup_board_loading(state: &mut AppState) {
    setup_board(state);
    state.bot_tasks.clear();
    state.work_loaded = false;
}

fn setup_board_error(state: &mut AppState) {
    setup_board(state);
    state.work_error = Some("error sending request for url (http://127.0.0.1:4100/api/tasks)".to_owned());
}

fn setup_spaces(state: &mut AppState) {
    state.active_section = NavSection::Spaces;
}

fn setup_spaces_query(state: &mut AppState) {
    setup_spaces(state);
    state.developer_mode = true;
}

fn setup_settings_general(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::General;
}

fn cli_providers_fixture() -> Vec<CliProviderStatus> {
    let model = |id: &str| CliModelEntry {
        id: id.to_owned(),
        label: None,
    };
    vec![
        CliProviderStatus {
            id: "codex".to_owned(),
            name: "OpenAI Codex".to_owned(),
            binary: "codex".to_owned(),
            installed: true,
            path: Some("/Users/operator/.local/bin/codex".to_owned()),
            version: Some("codex-cli 0.166.0".to_owned()),
            auth_state: "ready".to_owned(),
            auth_method: Some("oauth".to_owned()),
            account: Some("ChatGPT".to_owned()),
            plan: None,
            login_command: "codex login".to_owned(),
            note: None,
            models: vec![model("gpt-6.2-sol"), model("gpt-6.2-astra")],
            observed_at: "2026-12-03T06:00:00Z".to_owned(),
        },
        CliProviderStatus {
            id: "claude".to_owned(),
            name: "Claude Code".to_owned(),
            binary: "claude".to_owned(),
            installed: true,
            path: Some("/Users/operator/.local/bin/claude".to_owned()),
            version: Some("2.1.250".to_owned()),
            auth_state: "ready".to_owned(),
            auth_method: Some("oauth".to_owned()),
            account: Some("operator@example.com".to_owned()),
            plan: Some("Max (5x)".to_owned()),
            login_command: "claude auth login".to_owned(),
            note: None,
            models: vec![model("claude-opus-5-5")],
            observed_at: "2026-12-03T06:00:00Z".to_owned(),
        },
        CliProviderStatus {
            id: "antigravity".to_owned(),
            name: "Google Antigravity".to_owned(),
            binary: "agy".to_owned(),
            installed: true,
            path: Some("/Users/operator/.local/bin/agy".to_owned()),
            version: Some("antigravity 2.0.0".to_owned()),
            auth_state: "ready".to_owned(),
            auth_method: Some("oauth".to_owned()),
            account: None,
            plan: None,
            login_command: "agy".to_owned(),
            note: None,
            models: (0..20).map(|i| model(&format!("gemini-model-{i}"))).collect(),
            observed_at: "2026-12-03T06:00:00Z".to_owned(),
        },
        CliProviderStatus {
            id: "opencode".to_owned(),
            name: "OpenCode".to_owned(),
            binary: "opencode".to_owned(),
            installed: true,
            path: Some("/Users/operator/.opencode/bin/opencode".to_owned()),
            version: Some("opencode v2.1.1".to_owned()),
            auth_state: "needs_login".to_owned(),
            auth_method: None,
            account: None,
            plan: None,
            login_command: "opencode auth login".to_owned(),
            note: None,
            models: Vec::new(),
            observed_at: "2026-12-03T06:00:00Z".to_owned(),
        },
    ]
}

fn setup_settings_providers(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Providers;
    state.subscriptions.push(SubscriptionMetrics {
        profile_id: "cli:antigravity".to_owned(),
        profile_name: "Google Antigravity".to_owned(),
        provider: "antigravity".to_owned(),
        plan_type: None,
        status: "available".to_owned(),
        observed_at: None,
        error: None,
        windows: vec![
            QuotaWindow {
                id: "agy.gemini-5h".to_owned(),
                label: "Gemini · 5-hour".to_owned(),
                used_percent: 4.0,
                window_duration_mins: Some(300),
                resets_at: Some("2026-12-03T11:02:34Z".to_owned()),
            },
            QuotaWindow {
                id: "agy.gemini-weekly".to_owned(),
                label: "Gemini · Weekly".to_owned(),
                used_percent: 52.0,
                window_duration_mins: Some(10080),
                resets_at: Some("2026-12-08T06:04:44Z".to_owned()),
            },
        ],
        credits: None,
    });
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        ..Default::default()
    }));
}

/// The Bot Info panel's Telegram "Connect" button, "Create a routine" row, and Setup "Event triggers" Manage button (right-anchored).
const TELEGRAM_CONNECT: ClickAt = |w, _| (w - 63.0, 592.0);
const CREATE_ROUTINE: ClickAt = |w, _| (w - 195.0, 497.0);
const MANAGE_TRIGGERS: ClickAt = |w, _| (w - 63.0, 707.0);

fn setup_telegram_disconnected(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": false, "state": "disconnected",
        "paired": false, "tokenConfigured": false,
    })));
}

fn setup_telegram_pairing(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": false, "state": "pairing",
        "botUsername": "rushdino_dino_bot", "paired": false,
        "pairingCode": "K7Q2MX", "tokenConfigured": true,
    })));
}

/// Disconnect in the connected dialog (480 px, centred).
const TELEGRAM_DISCONNECT: ClickAt = |w, _| (w / 2.0 + 78.0, 300.0);

fn setup_telegram_busy(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({
        "botId": "main", "state": "disconnected", "tokenConfigured": false, "busy": true,
    })));
}

fn setup_telegram_load_error(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({ "loadError": "Server returned HTTP 502" })));
}

fn setup_telegram_connected(state: &mut AppState) {
    // The inspector card behind the dialog shows the same connection.
    state.telegram_status.insert(
        "main".to_owned(),
        BotTelegramStatus {
            state: "connected".to_owned(),
            bot_username: Some("rushdino_dino_bot".to_owned()),
        },
    );
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": true, "state": "connected",
        "botUsername": "rushdino_dino_bot", "paired": true,
        "allowedUsername": "operator", "tokenConfigured": true,
    })));
}

/// The chosen chat's header (64 px) ends 20 px before the 300 px panel, or before the window's
/// edge once the panel stacks under the chat (below 1100 px); the state select sits at its end.
fn channel_header_end(w: f32) -> f32 {
    if w < 1100.0 { w - 20.0 } else { w - 300.0 - 20.0 }
}
const CHANNEL_STATE_MENU: ClickAt = |w, _| (channel_header_end(w) - 45.0, 32.0);
const CHANNEL_STATE_BLOCKED: ClickAt = |w, _| (channel_header_end(w) - 55.0, 146.0);
/// The first list row, under the sidebar's 46 px header (48 px rail, 8 px inset).
const CHANNEL_FIRST_ROW: ClickAt = |_, _| (48.0 + 8.0 + 140.0, 72.0);
/// The first task row under "Started from this chat" in the active chat.
const CHANNEL_FIRST_TASK: ClickAt = |_, _| (520.0, 622.0);

/// `hh:mm` today (or `days_ago` days before) in the local zone, as the server's UTC stamp, so
/// the activity shows the same times on every run.
fn channel_stamp(days_ago: i64, hour: u32, minute: u32) -> String {
    (chrono::Local::now().date_naive() - chrono::Duration::days(days_ago))
        .and_hms_opt(hour, minute, 0)
        .and_then(|at| at.and_local_timezone(chrono::Local).single())
        .expect("the time exists locally")
        .with_timezone(&chrono::Utc)
        .to_rfc3339()
}

fn channels_fixture() -> serde_json::Value {
    let seat = |id: &str, name: &str, role: &str, user: Option<&str>| {
        json!({ "botId": id, "botName": name, "role": role, "accountUsername": user })
    };
    let channel = |id: &str, kind: &str, title: &str, state: &str, notes: &str, headline: &str,
                   summary: &str, held: u64, seats: serde_json::Value| {
        json!({
            "id": id, "platform": "telegram", "externalChatId": "-100", "externalThreadId": "",
            "kind": kind, "title": title, "state": state, "notes": notes,
            "conversationId": format!("channel-{id}"), "createdAt": "2026-11-30T08:00:00Z",
            "updatedAt": "2026-11-30T09:00:00Z", "messageCount": 4, "seats": seats,
            "headline": headline, "summary": summary,
            "summaryUpdatedAt": if summary.is_empty() { serde_json::Value::Null } else { json!("2026-12-04T18:40:00Z") },
            "heldCount": held,
        })
    };
    let act = |id: &str, kind: &str, bot: (&str, &str), text: &str, peer: Option<(&str, &str)>,
               title: Option<&str>, error: Option<&str>, at: String| {
        json!({
            "id": id, "kind": kind, "botId": bot.0, "botName": bot.1, "text": text,
            "peerBotId": peer.map(|p| p.0), "peerBotName": peer.map(|p| p.1), "taskTitle": title,
            "failed": error.is_some(), "errorCode": error.map(|_| "rate_limited"), "error": error, "at": at,
        })
    };
    let work = |id: &str, kind: &str, title: &str, bot: Option<(&str, &str)>, status: &str, task: Option<&str>| {
        json!({
            "id": id, "kind": kind, "title": title, "botId": bot.map(|b| b.0), "botName": bot.map(|b| b.1),
            "status": status, "needsYou": status == "needs_you", "taskId": task,
            "requestId": if kind == "question" { json!("req-1") } else { serde_json::Value::Null },
            "createdAt": "2026-12-04T18:00:00Z", "updatedAt": "2026-12-04T18:00:00Z",
        })
    };
    let person = |id: &str, name: &str, user: Option<&str>, role: &str| {
        json!({
            "platform": "telegram", "platformUserId": id, "displayName": name, "username": user,
            "role": role, "isOperator": role == "operator", "messageCount": 3, "lastMessageAt": null,
        })
    };
    let dino = ("main", "Dino");
    let builder = ("builder", "Builder");
    json!({
        // The server lists pending chats first.
        "channels": [
            channel("c2", "group", "Hanoi resellers", "pending", "", "", "", 4, json!([
                seat("main", "Dino", "lead", Some("rushdino_dino_bot")),
            ])),
            channel("c1", "group", "Acme VIP customers", "active",
                "Reply in English and keep it short. Never quote prices; pricing questions go to Minh.",
                "Chasing when order A-1042 ships",
                "Acme’s VIP buyers are chasing order A-1042. Ana Pereira needs it before Friday; the warehouse says it ships Thursday, and Dino has told her so.",
                0, json!([
                    seat("main", "Dino", "lead", Some("rushdino_dino_bot")),
                    seat("builder", "Builder", "observer", Some("rushdino_builder_bot")),
                ])),
            channel("c3", "dm", "Linh Tran", "active", "", "Wants the November invoice resent", "", 0, json!([
                seat("main", "Dino", "lead", Some("rushdino_dino_bot")),
            ])),
            channel("c4", "group", "Weekend volunteers with a really long group title", "paused", "",
                "Planning Saturday’s beach cleanup", "", 0, json!([
                    seat("linh-nguyen", "Linh Nguyễn", "lead", None),
                ])),
            channel("c5", "topic", "", "blocked", "", "", "", 0, json!([])),
        ],
        "activity": [
            act("out:4", "reply", dino, "replied in the chat", None, None, None, channel_stamp(0, 18, 40)),
            act("peer:3", "answer", builder, "answered Dino", Some(dino), None, None, channel_stamp(0, 18, 32)),
            act("peer:2", "ask", dino, "asked Builder a question", Some(builder), None, None, channel_stamp(0, 18, 21)),
            act("out:1", "reply", dino, "couldn't send a reply", None, None, Some("Too many requests"), channel_stamp(0, 18, 13)),
            act("task:t1", "task", dino, "started a task for Builder", Some(builder),
                Some("Confirm the A-1042 ship date with the warehouse"), None, channel_stamp(1, 16, 5)),
        ],
        "tasks": [
            work("task:t1", "task", "Confirm the A-1042 ship date with the warehouse", Some(builder), "in_progress", Some("t1")),
            work("input:req-1", "question", "Ana asks for 10% off her next order", Some(dino), "needs_you", None),
            work("task:t2", "task", "Resend the November invoice", None, "backlog", Some("t2")),
        ],
        "people": [
            person("777", "Kien", None, "operator"),
            person("42", "Ana Pereira", Some("ana"), "customer"),
            person("51", "Minh", Some("minh"), "staff"),
        ],
        "messages": [
            { "id": "m1", "direction": "in", "senderUserId": "42", "senderName": "Thao Nguyen", "senderRole": "customer",
              "text": "Hi! We resell in Hanoi and want to stock your tea.\nWho do we talk to about wholesale prices?", "state": "held", "createdAt": "2026-12-04T09:10:00Z" },
            { "id": "m2", "direction": "in", "senderUserId": "77", "senderName": "Spam bot", "text": "buy now", "state": "skipped", "createdAt": "2026-12-04T09:11:00Z" },
            { "id": "m3", "direction": "in", "senderUserId": "43", "senderName": "Bao", "senderRole": "customer",
              "text": "We need 200 boxes before Tet.", "state": "held", "createdAt": "2026-12-04T09:12:00Z" },
            { "id": "m4", "direction": "in", "senderUserId": "44", "senderName": "", "senderRole": "customer",
              "text": "<b>not bold</b> **not bold either**", "state": "held", "createdAt": "2026-12-04T09:14:00Z" },
        ],
    })
}

/// The pending chat (first in the list): its held messages, nothing done yet.
fn setup_channels(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["activity"] = json!([]);
    fixture["tasks"] = json!([]);
    fixture["people"] = json!([
        { "platform": "telegram", "platformUserId": "42", "displayName": "Thao Nguyen", "username": null,
          "role": "customer", "isOperator": false, "messageCount": 1, "lastMessageAt": null },
        { "platform": "telegram", "platformUserId": "43", "displayName": "Bao", "username": null,
          "role": "customer", "isOperator": false, "messageCount": 1, "lastMessageAt": null },
    ]);
    channels_snapshot::set(Some(fixture));
}

/// The active group with every section: summary, activity over two days, started work.
fn setup_channels_active(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["picked"] = json!("c1");
    channels_snapshot::set(Some(fixture));
    // The task the first work row opens on the Board.
    state.bot_tasks = vec![BotTask {
        id: "t1".to_owned(),
        title: "Confirm the A-1042 ship date with the warehouse".to_owned(),
        status: "in_progress".to_owned(),
        assigned_agent: Some("builder".to_owned()),
        created_by: "main".to_owned(),
        updated_at: "2026-12-04T18:00:00Z".to_owned(),
        created_at: "2026-12-04T18:00:00Z".to_owned(),
        ..Default::default()
    }];
    state.work_loaded = true;
}

/// An active DM the lead has not summarised, where nothing has happened yet.
fn setup_channels_empty_sections(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["picked"] = json!("c3");
    fixture["activity"] = json!([]);
    fixture["tasks"] = json!([]);
    fixture["people"] = json!([]);
    channels_snapshot::set(Some(fixture));
}

/// Each review section failed on its own; the page and the notes still work.
fn setup_channels_section_errors(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["picked"] = json!("c1");
    fixture["activityError"] = json!("Server returned HTTP 502");
    fixture["tasksError"] = json!("Server returned HTTP 502");
    fixture["peopleError"] = json!("Server returned HTTP 502");
    channels_snapshot::set(Some(fixture));
}

fn setup_channels_detail_loading(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["picked"] = json!("c1");
    fixture["detailLoading"] = json!(true);
    channels_snapshot::set(Some(fixture));
}

fn setup_channels_empty(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    channels_snapshot::set(Some(json!({ "channels": [] })));
}

fn setup_channels_error(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    channels_snapshot::set(Some(json!({ "error": "Server returned HTTP 502" })));
}

fn routines_fixture() -> serde_json::Value {
    json!({
        "items": [
            {
                "id": "loop-1", "agentId": "main", "name": "Morning briefing",
                "prompt": "Check unread work, summarize status, and raise blockers.",
                "cronExpr": "0 7 * * *", "timezone": "local", "enabled": true,
                "quietIfEmpty": true, "lastStatus": "completed",
                "lastRunAt": "2026-11-30T07:00:00Z", "nextRunAt": "2026-12-01T07:00:00Z",
            },
            {
                "id": "loop-2", "agentId": "main", "name": "Dependency check",
                "prompt": "Look for outdated crates and open a task for anything with a security advisory.",
                "intervalSecs": 21600, "timezone": "UTC", "enabled": false,
                "lastStatus": "failed", "lastError": "The bot was paused after 3 failures.",
                "lastRunAt": "2026-11-29T12:00:00Z",
            },
        ],
        "runs": {
            "loop-1": [
                { "id": "r1", "status": "completed", "summary": "3 tasks moved, no blockers.", "startedAt": "2026-11-30T07:00:00Z" },
                { "id": "r2", "status": "quiet", "startedAt": "2026-11-29T07:00:00Z" },
                { "id": "r3", "status": "skipped_paused", "startedAt": "2026-11-28T07:00:00Z" },
            ],
        },
        "history": "loop-1",
    })
}

fn setup_routines_list(_: &mut AppState) {
    routines_snapshot::set(Some(routines_fixture()));
}

fn setup_routines_form(_: &mut AppState) {
    let mut fixture = routines_fixture();
    fixture["form"] = json!("new");
    fixture["formError"] = json!("Could not reach the local server.");
    fixture["history"] = serde_json::Value::Null;
    routines_snapshot::set(Some(fixture));
}

/// Editing a saved routine: the fields hold its real values, not placeholders.
fn setup_routines_edit(_: &mut AppState) {
    let mut fixture = routines_fixture();
    fixture["form"] = json!("loop-1");
    fixture["history"] = serde_json::Value::Null;
    routines_snapshot::set(Some(fixture));
}

fn setup_routines_empty(_: &mut AppState) {
    routines_snapshot::set(Some(json!({ "items": [] })));
}

fn triggers_fixture() -> serde_json::Value {
    json!({
        "items": [
            {
                "id": "trig-1",
                "name": "PR review webhook",
                "targetBotId": "main",
                "source": "github",
                "eventFilter": "pull_request.*",
                "promptTemplate": "Review {{event}} safely and return to sleep:\n{{payload}}",
                "trustLevel": "external",
                "cooldownSeconds": 120,
                "enabled": true,
                "lastFiredAt": "2026-12-03T08:15:00Z",
                "createdAt": "2026-12-01T09:00:00Z",
                "updatedAt": "2026-12-03T08:15:00Z"
            },
            {
                "id": "trig-2",
                "name": "Deploy finish ping",
                "targetBotId": "main",
                "source": "ci",
                "eventFilter": "deploy.succeeded",
                "promptTemplate": "Verify release health for {{event}}",
                "trustLevel": "operator",
                "cooldownSeconds": 0,
                "enabled": false,
                "lastFiredAt": null,
                "createdAt": "2026-12-02T11:00:00Z",
                "updatedAt": "2026-12-02T11:00:00Z"
            }
        ],
        "deliveries": {
            "trig-1": [
                {
                    "id": "del-1",
                    "triggerId": "trig-1",
                    "eventType": "pull_request.opened",
                    "status": "dispatched",
                    "messageId": "msg-88",
                    "createdAt": "2026-12-03T08:15:00Z"
                },
                {
                    "id": "del-2",
                    "triggerId": "trig-1",
                    "eventType": "pull_request.synchronize",
                    "status": "cooldown",
                    "detail": "trigger inside cooldown window",
                    "createdAt": "2026-12-03T08:16:00Z"
                }
            ]
        },
        "deliveriesOpen": "trig-1"
    })
}

fn setup_triggers_list(_: &mut AppState) {
    triggers_snapshot::set(Some(triggers_fixture()));
}

fn setup_triggers_form(_: &mut AppState) {
    let mut fixture = triggers_fixture();
    fixture["form"] = json!("new");
    fixture["deliveriesOpen"] = serde_json::Value::Null;
    triggers_snapshot::set(Some(fixture));
}

fn settings_config_fixture() -> serde_json::Value {
    json!({
        "host": "127.0.0.1",
        "port": 4100,
        "data_dir": "/Users/operator/.rushdino",
        "log_level": "info",
        "limits": { "consecutive_failures_before_pause": 3 },
        "agent": { "typesafe_key_set": true },
    })
}

fn connectors_fixture() -> serde_json::Value {
    json!([
        { "name": "github", "status": { "kind": "connected" }, "tool_count": 12 },
        { "name": "linear", "status": { "kind": "connecting" }, "tool_count": 0 },
        { "name": "postgres", "status": { "kind": "error", "message": "Server exited during start-up" }, "tool_count": 0 },
    ])
}

fn update_status_fixture() -> rushdino_desktop::models::UpdateStatusSnapshot {
    serde_json::from_value(json!({
        "currentVersion": "0.1.3",
        "installSupported": true,
        "managedService": true,
        "mode": "auto",
        "effectiveMode": "auto",
        "staged": {
            "version": "0.1.4",
            "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        },
        "lastCheck": {
            "at": "2026-12-02T10:00:00Z",
            "error": null
        },
        "lastUpdate": {
            "version": "0.1.3",
            "status": "active",
            "at": "2026-11-28T09:00:00Z"
        },
        "applyRequested": false
    }))
    .unwrap()
}

fn setup_settings_general_devmode(state: &mut AppState) {
    setup_settings_general(state);
    state.developer_mode = true;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors_fixture())),
        update_status: Some(update_status_fixture()),
        ..Default::default()
    }));
}

fn setup_settings_general_devmode_end(state: &mut AppState) {
    setup_settings_general(state);
    state.developer_mode = true;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors_fixture())),
        update_status: Some(update_status_fixture()),
        scroll_to_bottom: true,
        ..Default::default()
    }));
}

fn setup_settings_general_connectors_error(state: &mut AppState) {
    setup_settings_general(state);
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Err("Server returned HTTP 502".to_owned())),
        ..Default::default()
    }));
}

// 7d segment: 169 px left of the 688 px page column's right padding edge.
const METRICS_RANGE_7D: ClickAt = |w, _| (336.0 + (w - 336.0 + 688.0) / 2.0 - 24.0 - 169.0, 37.0);

fn metrics_fixture() -> serde_json::Value {
    let days = ["2026-11-24", "2026-11-25", "2026-11-26", "2026-11-27", "2026-11-28", "2026-11-29", "2026-11-30"];
    let timeline: Vec<serde_json::Value> = days
        .iter()
        .enumerate()
        .map(|(i, day)| {
            let k = (i as f64 + 2.0) * if i == 4 { 0.3 } else { 1.0 };
            json!({
                "bucket": format!("{day}T00:00:00"), "llmCalls": (k * 30.0) as i64,
                "promptTokens": (k * 160_000.0) as i64, "completionTokens": (k * 12_000.0) as i64,
                "cacheReadTokens": (k * 95_000.0) as i64, "costUsd": k * 1.4,
                "avgTtftMs": if i == 2 { serde_json::Value::Null } else { json!(500.0 + k * 40.0) },
                "avgLatencyMs": 2800.0 + k * 300.0, "runs": (k * 3.0) as i64
            })
        })
        .collect();
    json!({
        "range": "7d", "bucketUnit": "day", "since": "2026-11-24T00:00:00Z",
        "totals": {
            "conversations": 18, "messages": 412, "llmCalls": 1086, "promptTokens": 5_790_000,
            "completionTokens": 432_000, "cacheReadTokens": 3_430_000, "totalTokens": 6_222_000,
            "estimatedCostUsd": 50.62, "serviceCostUsd": 1.2, "unpricedServiceRequests": 3,
            "avgTtftMs": 742.0, "avgLatencyMs": 4310.0, "runs": 108, "failedRuns": 5,
            "toolCalls": 2140, "toolErrors": 61, "logErrors": 2
        },
        "timeline": timeline,
        "models": [
            { "provider": "codex", "model": "gpt-6.2-sol", "totalTokens": 3_900_000 },
            { "provider": "claude", "model": "claude-opus-5-5", "totalTokens": 1_800_000 },
            { "provider": "codex", "model": "gpt-6.2-astra", "totalTokens": 522_000 }
        ],
        "services": [{ "requests": 40 }],
        "runStates": [{ "label": "completed", "count": 96 }, { "label": "failed", "count": 5 }, { "label": "cancelled", "count": 7 }],
        "logLevels": [{ "label": "warn", "count": 14 }, { "label": "error", "count": 2 }],
        "cache": { "calls": 1086, "hitRate": 0.59 }
    })
}

fn setup_metrics_with(state: &mut AppState, fixture: serde_json::Value) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Metrics;
    metrics_snapshot::set(Some(fixture));
}

fn setup_metrics(state: &mut AppState) {
    setup_metrics_with(state, json!({ "overview": metrics_fixture() }));
}

/// An older server: no cost, no cache, no latency sent; runs measured as zero.
fn setup_metrics_sparse(state: &mut AppState) {
    setup_metrics_with(
        state,
        json!({ "overview": { "bucketUnit": "day", "totals": { "totalTokens": 1200, "runs": 0, "toolCalls": 0 },
            "services": [{ "requests": 2 }] } }),
    );
}

fn setup_metrics_empty(state: &mut AppState) {
    setup_metrics_with(
        state,
        json!({ "range": "24h", "overview": { "bucketUnit": "hour", "totals": {
            "conversations": 0, "messages": 0, "llmCalls": 0, "totalTokens": 0, "promptTokens": 0,
            "completionTokens": 0, "estimatedCostUsd": 0.0, "runs": 0, "failedRuns": 0,
            "toolCalls": 0, "toolErrors": 0, "logErrors": 0 }, "cache": { "calls": 0 } } }),
    );
}

fn setup_metrics_error(state: &mut AppState) {
    setup_metrics_with(state, json!({ "error": "Server returned HTTP 500" }));
}

fn setup_metrics_refresh_error(state: &mut AppState) {
    setup_metrics_with(
        state,
        json!({ "overview": metrics_fixture(), "refreshError": "Server returned HTTP 502" }),
    );
}

fn metrics_tab(state: &mut AppState, tab: &str, extra: serde_json::Value) {
    state.developer_mode = true;
    let mut overview = metrics_fixture();
    let days = ["2026-11-24", "2026-11-25", "2026-11-26", "2026-11-27", "2026-11-28", "2026-11-29", "2026-11-30"];
    overview["toolActivity"] = json!({
        "timeline": days.iter().enumerate().map(|(i, d)| {
            let (ok, failed, blocked) = ([0, 120, 210, 260, 80, 300, 340][i], [0, 4, 9, 6, 2, 12, 8][i], [0, 1, 0, 3, 0, 2, 1][i]);
            json!({ "bucket": d, "succeeded": ok, "failed": failed, "blocked": blocked, "running": if i == 6 { 2 } else { 0 } })
        }).collect::<Vec<_>>(),
        "hours": days.iter().skip(1).flat_map(|d| (8..19).map(move |h| json!({ "date": d, "hour": h,
            "succeeded": (h * 7 + d.len()) % 23, "failed": if h == 14 { 3 } else { 0 }, "blocked": 0, "running": 0 }))).collect::<Vec<_>>(),
        "firstRecordedAt": "2026-11-24T20:00:00Z", "until": "2026-11-30T12:00:00Z",
        "tools": ["bash", "file_read", "file_edit", "web_fetch", "grep", "routines"]
    });
    let tool = |name: &str, calls: i64, failed: i64, p95: Option<f64>| json!({ "name": name, "calls": calls,
        "succeeded": calls - failed, "failed": failed, "blocked": 0, "running": 0, "timedCalls": calls,
        "p95DurationMs": p95, "totalDurationMs": p95.map(|p| p * calls as f64 * 0.4),
        "quality": days.iter().skip(2).enumerate().map(|(i, d)| json!({ "bucket": d, "judged": 10 + i,
            "irrelevant": i % 3, "argumentMismatch": (i + 1) % 2, "unhelpful": i % 4 })).collect::<Vec<_>>() });
    overview["toolOptimization"] = json!({ "tools": [
        tool("bash", 620, 31, Some(18_400.0)), tool("file_read", 810, 4, Some(240.0)),
        tool("file_edit", 340, 22, Some(900.0)), tool("web_fetch", 96, 21, Some(6_200.0)),
        tool("grep", 260, 0, Some(410.0)), tool("routines", 6, 0, None)
    ] });
    let mut fixture = json!({ "overview": overview, "tab": tab });
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        fixture[k] = v;
    }
    setup_metrics_with(state, fixture);
}

fn setup_metrics_tools(state: &mut AppState) {
    metrics_tab(state, "Tools", json!({}));
}

/// One tool picked and its read failed: the error and Retry replace that section only.
fn setup_metrics_tools_error(state: &mut AppState) {
    metrics_tab(state, "Tools", json!({ "tool": "web_fetch", "tabError": "Server returned HTTP 502" }));
}

fn setup_metrics_cache(state: &mut AppState) {
    let points: Vec<serde_json::Value> = (1..=40)
        .map(|i| {
            let prompt = 18_000 + i * 900;
            let cached = if i % 9 == 0 { serde_json::Value::Null } else if i % 7 == 0 { json!(2_000) } else { json!(prompt - 3_000) };
            json!({ "callIndex": i, "model": "gpt-6.2-sol", "promptTokens": prompt, "cacheReadTokens": cached,
                "uncachedTokens": cached.as_i64().map(|c| prompt - c) })
        })
        .collect();
    metrics_tab(state, "Cache", json!({ "cache": {
        "conversations": [{ "id": "c1", "title": "Refactor the billing worker" }, { "id": "c2", "title": "" }],
        "selectedConversationId": "c1", "points": points,
        "summary": { "calls": 40, "reportedCalls": 36, "cacheReadTokens": 1_020_000, "hitRate": 0.71 }
    } }));
}

fn breakdown_group(key: &str, calls: i64, scale: f64) -> serde_json::Value {
    json!({ "key": key, "figures": { "calls": calls, "meanPromptBreakdown": {
        "l1Static": 2_400.0, "l2Slow": 1_100.0 * scale, "l3Fast": 300.0, "toolDefinitions": 5_200.0,
        "history": 9_000.0 * scale, "ephemeralContext": 600.0, "toolResults": 4_100.0 * scale, "unattributed": 120.0 } } })
}

fn setup_metrics_breakdown(state: &mut AppState) {
    let groups: Vec<serde_json::Value> = ["2026-11-25", "2026-11-26", "2026-11-27", "2026-11-28", "2026-11-29", "2026-11-30"]
        .iter()
        .enumerate()
        .map(|(i, d)| breakdown_group(d, 20 + i as i64 * 12, 0.6 + i as f64 * 0.2))
        .collect();
    metrics_tab(state, "Breakdown", json!({ "breakdown": { "groups": groups } }));
}

fn setup_metrics_breakdown_empty(state: &mut AppState) {
    metrics_tab(state, "Breakdown", json!({ "breakdown": { "groups": [] } }));
}

fn setup_metrics_compare(state: &mut AppState) {
    let figures = |calls: i64, prompt: f64, hit: f64, cost: i64, p50: f64, scale: f64| {
        breakdown_group("", calls, scale)["figures"].clone().as_object().cloned().map(|mut f| {
            f.extend(json!({ "turns": calls / 3, "tokensPerTurn": { "prompt": prompt, "completion": 1_400.0 },
                "cacheHitRate": hit, "costPerTurnMicroUsd": cost, "latencyP50Ms": p50, "latencyP95Ms": p50 * 3.1,
                "llmIterationsPerTurn": 3.2, "toolCallsPerTurn": 2.4, "failureRate": 0.03 })
                .as_object().cloned().unwrap_or_default());
            serde_json::Value::Object(f)
        })
    };
    metrics_tab(state, "Compare", json!({
        "catalog": [["gpt-6.2-sol", "claude-opus-5-5"], ["main", "research"], ["chat", "background_task"]],
        "a": { "model": "gpt-6.2-sol" }, "b": { "model": "claude-opus-5-5" },
        "compare": {
            "rolledUpThrough": "2026-11-29",
            "a": { "figures": figures(300, 41_000.0, 0.62, 21_000, 3_900.0, 1.0) },
            "b": { "figures": figures(240, 36_500.0, 0.71, 34_000, 4_600.0, 0.8) },
            "delta": { "calls": -60, "turns": -20, "tokensPerTurn": { "prompt": -4_500.0, "completion": 0.0 },
                "cacheHitRate": 0.09, "costPerTurnMicroUsd": 13_000, "latencyP50Ms": 700.0, "latencyP95Ms": 2_170.0,
                "llmIterationsPerTurn": 0.0, "toolCallsPerTurn": 0.0, "failureRate": 0.0, "meanPromptBreakdown": {} }
        }
    }));
}

fn setup_metrics_compare_prompt(state: &mut AppState) {
    metrics_tab(state, "Compare", json!({ "catalog": [["gpt-6.2-sol"], [], ["chat"]] }));
}

fn setup_metrics_bottlenecks(state: &mut AppState) {
    metrics_tab(state, "Bottlenecks", json!({ "bottlenecks": {
        "promptParts": [
            { "part": "toolResults", "tokens": 1_820_000, "share": 0.31, "within": "history", "traceIds": ["t2"] },
            { "part": "toolDefinitions", "tokens": 1_100_000, "share": 0.19 }
        ],
        "tools": [{ "name": "bash", "calls": 620, "resultTokens": 910_000, "meanResultTokens": 1_468, "carriedTokens": 2_400_000, "traceIds": ["t3"] }],
        "skills": { "note": "Index cost is per call; body cost is when a skill is opened.", "items": [] },
        "cacheBreaks": [{ "conversationId": "conversation-0123456789", "botId": "main", "breaks": 3, "cacheWriteTokensAfter": 54_000 }],
        "loops": [{ "traceId": "t1", "conversationId": "conversation-9876543210", "botId": "research", "llmCalls": 42, "toolCalls": 41, "totalTokens": 1_300_000 }]
    } }));
}

fn setup_metrics_bottlenecks_error(state: &mut AppState) {
    metrics_tab(state, "Bottlenecks", json!({ "tabError": "Server returned HTTP 500" }));
}

/// A tab chosen earlier, then Developer mode turned off: Overview, no tab bar.
fn setup_metrics_devmode_off(state: &mut AppState) {
    metrics_tab(state, "Compare", json!({}));
    state.developer_mode = false;
}

fn brain_fixture() -> BrainData {
    use rushdino_desktop::models::space_build::BuildRepo;

    let record = |id: &str, kind: &str, text: &str, evidence: usize, updated: &str| DerivedRecord {
        id: id.to_owned(),
        scope: "global".to_owned(),
        kind: kind.to_owned(),
        subject: "user".to_owned(),
        attribute: "workflow".to_owned(),
        tier: "short_term".to_owned(),
        text: text.to_owned(),
        evidence: (0..evidence).map(|i| format!("obs-{id}-{i}")).collect(),
        status: "active".to_owned(),
        version: 1,
        created_at: "2026-11-12T09:00:00Z".to_owned(),
        updated_at: updated.to_owned(),
        ..Default::default()
    };
    let mut guidance = record(
        "rec-guidance",
        "guidance",
        "When a test fails, say so with the output before anything else.",
        4,
        "2026-11-27T09:00:00Z",
    );
    guidance.target = Some("main".to_owned());
    guidance.conditions = "a test fails".to_owned();
    guidance.effect = Some(GuidanceEffect {
        opportunities: 31,
        complied: 28,
        verdict: "measured".to_owned(),
        ..Default::default()
    });
    let mut retired = record("rec-old", "memory", "The web app uses npm.", 1, "2026-11-13T09:00:00Z");
    retired.status = "retired".to_owned();
    // Merged at 03:10 today in the local zone, so its row shows the same change on every run.
    let merged_today = chrono::Local::now()
        .date_naive()
        .and_hms_opt(3, 10, 0)
        .and_then(|at| at.and_local_timezone(chrono::Local).single())
        .expect("03:10 today exists locally")
        .to_rfc3339();
    let in_project = |mut record: DerivedRecord| {
        record.memory_scope = "project:repo-rushdino".to_owned();
        record
    };
    let mut builder_only = record(
        "rec-clippy",
        "memory",
        "Run `cargo clippy` from inside `crates/desktop` before handing work back.",
        2,
        "2026-11-22T09:00:00Z",
    );
    builder_only.memory_scope = "bot:builder".to_owned();
    let records = vec![
        in_project(record(
            "rec-bun",
            "memory",
            "The web app uses `bun`, not npm; tests run with `bun run --cwd web test`.",
            3,
            &merged_today,
        )),
        record("rec-short", "memory", "You like short answers that keep technical terms as they are.", 6, "2026-11-25T09:00:00Z"),
        in_project(record("rec-branch", "memory", "Branches are `<type>/<topic>`, branched from `dev`; PRs target `dev`.", 2, "2026-11-20T09:00:00Z")),
        in_project(record("rec-schema", "memory", "Schema changes go in new migrations only, such as `crates/common/migrations/20261204120000_channel_review.sql`.", 1, "2026-11-18T09:00:00Z")),
        builder_only,
        guidance,
        retired,
    ];
    let pin = |id: &str, text: &str, delivered: bool| PinnedInstruction {
        id: id.to_owned(),
        text: text.to_owned(),
        subject: "user".to_owned(),
        attribute: "git".to_owned(),
        source_message_id: Some("msg-1".to_owned()),
        created_at: "2026-11-21T09:00:00Z".to_owned(),
        updated_at: "2026-11-30T09:42:00Z".to_owned(),
        delivered,
        ..Default::default()
    };
    let pins = vec![
        pin("pin-push", "Ask before pushing, opening a PR or writing to the issue tracker.", true),
        pin("pin-keychain", "Never touch ~/.rushdino or the Keychain without asking.", true),
    ];
    let change = |id: &str, actor: &str, kind: &str, action: &str, op: &str, record: Option<&str>, text: &str, at: &str, undoable: bool| BrainChange {
        id: id.to_owned(),
        at: at.to_owned(),
        actor: actor.to_owned(),
        kind: kind.to_owned(),
        action: action.to_owned(),
        operation: op.to_owned(),
        text: Some(text.to_owned()),
        record_id: record.map(str::to_owned),
        undoable,
        ..Default::default()
    };
    let mut pin_add = change("pin-push", "main", "pin", "added", "pin_add", None, "Ask before pushing, opening a PR or writing to the issue tracker.", "2026-11-30T09:42:00Z", false);
    pin_add.pin_id = Some("pin-push".to_owned());
    let mut merged = change("chg-merge", "dreamer", "memory", "edited", "merge", Some("rec-bun"), "The web app uses `bun`, not npm; tests run with `bun run --cwd web test`.", &merged_today, true);
    merged.previous_text = Some("The web app uses npm.".to_owned());
    merged.reason = Some("Merged with an older npm memory.".to_owned());
    let mut undone = change("chg-retire", "dreamer", "memory", "retired", "retire", Some("rec-old"), "The web app uses npm.", "2026-11-29T22:00:00Z", false);
    undone.undone_at = Some("2026-11-30T08:00:00Z".to_owned());
    let changes = vec![
        pin_add,
        merged,
        undone,
        change("chg-guid", "dreamer", "guidance", "added", "add", Some("rec-guidance"), "When a test fails, say so with the output before anything else.", "2026-11-27T09:00:00Z", true),
        change("chg-short", "main", "memory", "added", "add", Some("rec-short"), "You like short answers that keep technical terms as they are.", "2026-11-25T09:00:00Z", true),
        change("chg-bun", "dreamer", "memory", "added", "add", Some("rec-bun"), "The web app uses bun.", "2026-11-12T09:00:00Z", false),
    ];
    let skill = |name: &str, description: &str, built_in: bool, used_by: &[&str]| SkillRecord {
        name: name.to_owned(),
        description: description.to_owned(),
        instructions: format!("# {name}\n\n{description}.\n\n1. Read the request.\n2. Do the work.\n3. Report what changed."),
        path: format!("~/.rushdino/skills/{name}/SKILL.md"),
        tools: vec!["read".to_owned(), "shell".to_owned()],
        is_built_in: built_in,
        enabled: true,
        used_by: used_by
            .iter()
            .map(|n| SkillUser { id: n.to_lowercase(), name: (*n).to_owned() })
            .collect(),
    };
    let mut data = BrainData::default();
    data.records = BrainLoad::Ready(records);
    data.pins = BrainLoad::Ready(pins);
    data.changes = BrainLoad::Ready(changes);
    data.projects = BrainLoad::Ready(vec![BuildRepo {
        id: "repo-rushdino".to_owned(),
        name: "RushDino".to_owned(),
        path: "~/Code/RushDino".to_owned(),
        ..Default::default()
    }]);
    data.skills = BrainLoad::Ready(vec![
            skill("handoff", "Hands a task to another bot with its context", true, &["Ankylo"]),
            skill("release-notes", "Writes release notes from merged pull requests", false, &[]),
            skill("code-review", "Reviews a branch against the coding standards", false, &["Ankylo", "Triceratops"]),
    ]);
    data
}

fn setup_brain(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    state.brain = brain_fixture();
}

fn setup_brain_collapsed(state: &mut AppState) {
    setup_brain(state);
    state.page_sidebars.toggle(NavSection::Brain);
}

fn setup_brain_undo_failed(state: &mut AppState) {
    setup_brain(state);
    state.brain.undo.insert(
        "chg-guid".to_owned(),
        UndoState::Failed("Can't undo this: the record changed since".to_owned()),
    );
}

fn setup_brain_loading(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    state.brain = BrainData::default();
    state.brain.begin_load();
}

fn setup_brain_error(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    state.brain = BrainData::default();
    state.brain.records = BrainLoad::Failed("The server timed out.".to_owned());
}

fn learning_fixture() -> BrainData {
    let mut data = brain_fixture();
    if let BrainLoad::Ready(records) = &mut data.records {
        let staged = DerivedRecord {
            id: "rec-staged".to_owned(),
            scope: "global".to_owned(),
            kind: "guidance".to_owned(),
            text: "Always paste failing test names before fixing.".to_owned(),
            status: "staged".to_owned(),
            evidence: vec!["msg-1".to_owned(), "msg-2".to_owned()],
            created_at: "2026-12-03T06:00:00Z".to_owned(),
            updated_at: "2026-12-03T06:00:00Z".to_owned(),
            ..Default::default()
        };
        records.insert(0, staged);
    }
    data.skill_proposals = BrainLoad::Ready(vec![SkillProposal {
        id: "prop-review-tests".to_owned(),
        dream_id: "dream-9".to_owned(),
        skill: "code-review".to_owned(),
        base_hash: "sha256:abc".to_owned(),
        candidate: "# code-review\n\nReviews a branch against standards and verifies tests pass.".to_owned(),
        diff: "- 2. Do the work.\n+ 2. Run cargo clippy and targeted tests before approving.".to_owned(),
        rationale: "Two recent reviews missed compilation failures before sign-off.".to_owned(),
        evidence: vec!["run-42: missed cargo test regression".to_owned()],
        status: "proposed".to_owned(),
        created_at: "2026-12-03T05:30:00Z".to_owned(),
        decided_at: None,
        applied_at: None,
    }]);
    data.health = BrainLoad::Ready(DreamHealthDigest {
        calibration: CalibrationSummary {
            labeled: 12,
            opportunity_agreement: Some(0.92),
            compliance_agreement: Some(0.83),
        },
        calibration_circuit_breaker_tripped: false,
        guidance_active: 5,
        guidance_staged: 1,
        guidance_reverted: 1,
        guidance_retired: 2,
        operator_undos: 1,
        sim_stale_model: 0,
        sim_rejected: 1,
        tool_errors_7d: 3,
        corrections_7d: 2,
        pending_skill_proposals: 1,
        queued_learning_agenda: 1,
        flagged_research_briefs: 1,
    });
    data.sim = BrainLoad::Ready(vec![
        SimEntry {
            id: "sim-1".to_owned(),
            dream_id: Some("dream-9".to_owned()),
            change_id: Some("chg-guid".to_owned()),
            proposal_id: None,
            record_id: Some("rec-staged".to_owned()),
            issue_key: "missed-test-output".to_owned(),
            target_scope: "global".to_owned(),
            target_model: "claude-sonnet-4".to_owned(),
            edit_diff: "+ Always paste failing test names before fixing.".to_owned(),
            rationale: "Avoids hiding test assertions during debugging.".to_owned(),
            predicted_effect: "Fewer back-and-forth turns when diagnosing failures.".to_owned(),
            observed_effect: Some("Followed in 2 of 2 recent runs.".to_owned()),
            status: "staged".to_owned(),
            created_at: "2026-12-03T06:00:00Z".to_owned(),
            updated_at: "2026-12-03T06:00:00Z".to_owned(),
        },
        SimEntry {
            id: "sim-2".to_owned(),
            dream_id: Some("dream-7".to_owned()),
            change_id: Some("chg-merge".to_owned()),
            proposal_id: None,
            record_id: Some("rec-bun".to_owned()),
            issue_key: "wrong-package-manager".to_owned(),
            target_scope: "project:rushdino".to_owned(),
            target_model: "claude-sonnet-4".to_owned(),
            edit_diff: "+ The web app uses bun, not npm.".to_owned(),
            rationale: "Corrected repeated npm usage.".to_owned(),
            predicted_effect: "Zero npm invocations in web/.".to_owned(),
            observed_effect: Some("Verified across 6 runs.".to_owned()),
            status: "applied".to_owned(),
            created_at: "2026-11-30T03:10:00Z".to_owned(),
            updated_at: "2026-12-01T08:00:00Z".to_owned(),
        },
    ]);
    data.agenda = BrainLoad::Ready(vec![
        LearningAgendaItem {
            id: "ag-1".to_owned(),
            gap_key: "gpui-dialog-focus".to_owned(),
            target_scope: "skill:desktop-ui".to_owned(),
            query: "GPUI gpui_component Dialog focus management keyboard escape".to_owned(),
            summary: "Verify focus traps inside nested GPUI dialogs.".to_owned(),
            evidence: vec!["tool_error: escape handled twice".to_owned()],
            occurrence_count: 3,
            priority: 80,
            status: "queued".to_owned(),
            brief_id: None,
            last_error: None,
            created_at: "2026-12-03T07:00:00Z".to_owned(),
            updated_at: "2026-12-03T07:00:00Z".to_owned(),
        },
        LearningAgendaItem {
            id: "ag-2".to_owned(),
            gap_key: "sqlite-wal-checkpoint".to_owned(),
            target_scope: "global".to_owned(),
            query: "sqlx sqlite WAL checkpoint busy timeout best practices".to_owned(),
            summary: "Researched SQLite lock contention under concurrent triggers.".to_owned(),
            evidence: vec!["database is locked in dream writeback".to_owned()],
            occurrence_count: 2,
            priority: 65,
            status: "researched".to_owned(),
            brief_id: Some("brief-1".to_owned()),
            last_error: None,
            created_at: "2026-12-02T04:00:00Z".to_owned(),
            updated_at: "2026-12-02T05:00:00Z".to_owned(),
        },
    ]);
    data.briefs = BrainLoad::Ready(vec![ResearchBrief {
        id: "brief-1".to_owned(),
        agenda_id: "ag-2".to_owned(),
        dream_id: "dream-8".to_owned(),
        provenance: "third_party".to_owned(),
        target_scope: "global".to_owned(),
        query: "sqlx sqlite WAL checkpoint busy timeout best practices".to_owned(),
        summary: "Set busy_timeout >= 5000ms and serialize write transactions through one pool.".to_owned(),
        sources: vec![ResearchSource {
            title: "SQLite PRAGMA busy_timeout docs".to_owned(),
            url: "https://sqlite.org/pragma.html#pragma_busy_timeout".to_owned(),
            snippet: "Sets a sleep handler when another connection holds the write lock.".to_owned(),
        }],
        lint_status: "flagged".to_owned(),
        lint_findings: vec!["Matched imperative phrasing in external snippet".to_owned()],
        proposal_id: Some("prop-review-tests".to_owned()),
        freshness_at: "2026-12-02T05:00:00Z".to_owned(),
        created_at: "2026-12-02T05:00:00Z".to_owned(),
    }]);
    data
}

fn setup_brain_skill_proposals(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    state.brain = learning_fixture();
}

fn setup_brain_learning(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    state.brain = learning_fixture();
}

// ---------------------------------------------------------------------------------------------
// Fixture builders
// ---------------------------------------------------------------------------------------------

fn message(id: &str, role: ChatRole, content: &str, at: &str) -> ChatMessage {
    ChatMessage {
        id: id.to_owned(),
        role,
        content: content.to_owned(),
        tool_calls: None,
        rich_content: None,
        thinking: None,
        created_at: Some(at.to_owned()),
        trace_id: None,
    }
}

fn team_message(
    id: &str,
    from: &str,
    to: &str,
    content: &str,
    at: &str,
    state: &str,
) -> TeamMessage {
    TeamMessage {
        id: id.to_owned(),
        from_agent: from.to_owned(),
        to_agent: to.to_owned(),
        content: content.to_owned(),
        read: true,
        created_at: at.to_owned(),
        state: state.to_owned(),
        reply_to_message_id: None,
        failure_reason: None,
        kind: None,
        mission_id: None,
        loop_id: None,
    }
}

fn run(state: &str, error: Option<&str>, active_tool: Option<&str>) -> ConversationRun {
    ConversationRun {
        id: "run-1".to_owned(),
        state: state.to_owned(),
        error: error.map(str::to_owned),
        title: None,
        active_tool: active_tool.map(str::to_owned),
        provider: Some("openai".to_owned()),
        model: Some("gpt-6.2-sol".to_owned()),
        conversation_id: Some("desktop".to_owned()),
        abort_requested: None,
        trace_id: None,
        plan: Vec::new(),
    }
}

fn set_run(state: &mut AppState, run: ConversationRun) {
    if let Some(cs) = state.conversation_state.as_mut() {
        cs.active_run = Some(run);
    }
}

fn set_requests(state: &mut AppState, request: serde_json::Value) {
    let request: InputRequest =
        serde_json::from_value(request).expect("valid input request fixture");
    if let Some(cs) = state.conversation_state.as_mut() {
        cs.pending_input_requests = vec![request];
    }
}

fn apply_base_fixture(state: &mut AppState) {
    // Reset everything a scene may have changed.
    settings_snapshot::set(None);
    connect_snapshot::set_waiting(None);
    telegram_snapshot::set(None);
    routines_snapshot::set(None);
    triggers_snapshot::set(None);
    channels_snapshot::set(None);
    metrics_snapshot::set(None);
    dev_snapshot::set(None);
    state.show_server_connect = false;
    state.saved_servers = SavedServers::default();
    state.active_server = Some(ActiveServerInfo {
        profile_id: Some("local".to_owned()),
        name: "This computer".to_owned(),
        kind: ServerKind::Local,
        api_url: None,
        from_env: false,
    });
    state.developer_mode = false;
    state.team_activity.clear();
    state.space_pages = Default::default();
    state.direct_bot_messages.clear();
    state.feed_error = None;
    state.last_error = None;
    state.active_settings_section = SettingsSectionKind::General;
    let health = HealthResponse {
        status: "ok".to_owned(),
        version: Some("0.1.3".to_owned()),
        provider: Some("openai".to_owned()),
        chat_ready: Some(true),
        connection_required: Some(false),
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
            Some("gpt-6.2-sol"),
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

    state.messages = Arc::new(vec![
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
    ]);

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

    let task = |id: &str, title: &str, status: &str, agent: Option<&str>, done_at: Option<&str>| {
        BotTask {
            id: id.to_owned(),
            title: title.to_owned(),
            status: status.to_owned(),
            assigned_agent: agent.map(str::to_owned),
            updated_at: "2026-11-29T18:00:00Z".to_owned(),
            completed_at: done_at.map(str::to_owned),
            ..Default::default()
        }
    };
    state.bot_tasks = vec![
        task("t1", "Run web tests for PR #482", "in_progress", Some("builder"), None),
        task("t2", "Draft release notes 0.9.2", "in_progress", Some("linh-nguyen"), None),
        task("t3", "Fix SSE reconnect cursor", "done", Some("builder"), Some("2026-11-29T17:40:00Z")),
        task("t4", "Review PR #482", "done", Some("reviewer"), Some("2026-11-29T17:20:00Z")),
        task("t5", "Remove legacy icon rail", "done", Some("architect"), Some("2026-11-29T16:00:00Z")),
        task("t6", "Migrate bots to SQLite", "done", Some("build-lead"), Some("2026-11-29T15:00:00Z")),
        task("t7", "Plan Q1 roadmap", "backlog", None, None),
    ];
    state.work_loaded = true;
    state.work_error = None;
    state.board_task_id = None;
    state.page_sidebars = Default::default();
    let profile = |id: &str, name: &str, kind: &str, default_model: &str| ProviderProfileSummary {
        id: id.to_owned(),
        name: name.to_owned(),
        provider_kind: kind.to_owned(),
        auth_method: Some("oauth".to_owned()),
        base_url: None,
        default_model: default_model.to_owned(),
    };
    state.provider_profiles = vec![
        profile("codex-prolite", "Codex Pro", "openai", "gpt-6.2-sol"),
        profile("claude-max", "Claude Max", "anthropic", "claude-opus-5-5"),
    ];
    let model = |id: &str, name: &str| AvailableModel {
        id: id.to_owned(),
        name: Some(name.to_owned()),
        reasoning_efforts: Some(["low", "medium", "high", "xhigh", "max"].map(str::to_owned).to_vec()),
        is_free: None,
    };
    state.provider_models.insert(
        "codex-prolite".to_owned(),
        vec![model("gpt-6.2-sol", "GPT-6.2 Sol"), model("gpt-6.2-astra", "GPT-6.2 Astra")],
    );
    state
        .provider_models
        .insert("claude-max".to_owned(), vec![model("claude-opus-5-5", "Claude Opus 5.5")]);
    state.telegram_status.insert(
        "main".to_owned(),
        BotTelegramStatus {
            state: "disconnected".to_owned(),
            bot_username: None,
        },
    );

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
        color: None,
        avatar: None,
        space_owner: None,
        space_id: space_id.map(str::to_owned),
        space_lead,
        team_role: None,
        reports_to: None,
        autopull_paused: false,
        model_tier: None,
        profile_id: None,
        model: None,
        effort: effort.map(str::to_owned),
        resolved_model: resolved_model.map(str::to_owned),
        model_source: resolved_model.map(|_| "default".to_owned()),
        mood: AgentMood::Idle,
        active_task: None,
        current_step: None,
        pending_inbox_count: 0,
        pending_approval_count: 0,
        last_completed_at: None,
        last_outcome_at: None,
    }
}

fn setup_space_build(state: &mut AppState) {
    use rushdino_desktop::models::space_build::{BuildGitStatus, BuildRepo, BuildSession, BuildSessionDetail, ThreadMessages};
    use rushdino_desktop::models::space_pages::{BuildSelection, Load};
    state.active_section = NavSection::Spaces;
    state.space_pages.active = Some("build".to_owned());
    state.space_pages.spaces_loaded = true;
    for (id, name) in [("build-lead", "Build Lead"), ("build-engineer", "Builder"), ("build-reviewer", "Reviewer"), ("build-qa", "QA Tester")] {
        state.agents.push(fixture_agent(id, name, "Build team", None, false, None, None));
    }
    let repos: Vec<BuildRepo> = serde_json::from_value(json!([
        { "id": "r1", "name": "RushDino", "path": "/Users/operator/Code/RushDino", "updatedAt": "2026-11-30T10:00:00Z", "pinnedAt": null },
        { "id": "r2", "name": "TravelDex", "path": "/Users/operator/Code/TravelDex", "updatedAt": "2026-11-29T10:00:00Z" },
        { "id": "r3", "name": "landing", "path": "/Users/operator/Code/landing", "updatedAt": "2026-11-28T10:00:00Z" }
    ])).unwrap();
    let sessions: Vec<BuildSession> = serde_json::from_value(json!([
        { "id": "s1", "title": "Fix composer upload + IME", "repoId": "r1", "projectName": "RushDino", "repoPath": "/Users/operator/Code/RushDino",
          "baseBranch": "dev", "branchName": "build/fix-composer-upload-s1", "worktreePath": "/Users/operator/Code/RushDino/.rushdino/worktrees/fix-composer-upload-s1",
          "conversationId": "c1", "missionId": "m1", "status": "building", "summary": "Send stays enabled during upload, and ⌘↵ sends twice while the IME is composing. Fix both, with tests, in one PR to dev.",
          "createdAt": "2026-11-30T09:40:00Z", "updatedAt": "2026-11-30T10:05:00Z", "activeRunId": "run1", "activeRunState": "running" },
        { "id": "s2", "title": "Board list view", "repoId": "r1", "status": "waiting_user", "conversationId": "c2", "updatedAt": "2026-11-30T09:00:00Z", "pinnedAt": "2026-11-20T09:00:00Z" },
        { "id": "s3", "title": "SSE reconnect cursor", "repoId": "r1", "status": "done", "conversationId": "c3", "updatedAt": "2026-11-29T09:00:00Z" },
        { "id": "s4", "title": "Migrate bots to SQLite", "repoId": "r1", "status": "intake", "conversationId": "c4", "updatedAt": "2026-11-28T09:00:00Z" },
        { "id": "s5", "title": "Trip import", "repoId": "r2", "status": "blocked", "conversationId": "c5", "updatedAt": "2026-11-27T09:00:00Z" }
    ])).unwrap();
    let detail: BuildSessionDetail = serde_json::from_value(json!({
        "session": sessions[0].clone_json(),
        "project": { "id": "r1", "name": "RushDino", "path": "/Users/operator/Code/RushDino" },
        "tasks": [
            { "id": "t1", "title": "Fix upload send + ⌘↵ double send", "status": "done", "assignedAgent": "build-engineer" },
            { "id": "t2", "title": "Review the change", "status": "review", "assignedAgent": "build-reviewer" },
            { "id": "t3", "title": "Run the web tests", "status": "in_progress", "assignedAgent": "build-qa" }
        ],
        "teamMessages": [
            { "id": "p1", "from_agent": "main", "to_agent": "build-engineer", "kind": "request", "created_at": "2026-11-30T09:42:00Z",
              "content": "Fix both bugs in ChatComposer.tsx: the send button during upload and the ⌘↵ double send. Keep the IME path covered by a test." },
            { "id": "p2", "from_agent": "build-engineer", "to_agent": "build-reviewer", "kind": "review_request", "created_at": "2026-11-30T09:55:00Z",
              "content": "canSend now waits for uploads, Enter is skipped while composing, and the IME path has a test. +15 −3 in 2 files." },
            { "id": "p3", "from_agent": "build-reviewer", "to_agent": "main", "kind": "deliverable", "created_at": "2026-11-30T10:01:00Z",
              "content": "Approved. Matches the issue, no regressions in the composer tests." }
        ]
    })).unwrap();
    let mut thread = ThreadMessages::new("c1");
    thread.apply(serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "9",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "[Build Session: Fix composer · RushDino]\n\nSend stays enabled during upload and ⌘↵ sends twice with the IME. Fix both, with tests, one PR to dev.", "created_at": "2026-11-30T09:40:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } },
            { "message": { "id": "m2", "role": "assistant", "content": "On it. Builder takes the fix, Reviewer checks it and QA runs the web tests.", "created_at": "2026-11-30T09:41:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "2" } }
        ],
        "state": { "activeRun": { "id": "run1", "state": "running" }, "pendingInputRequests": [] }
    })).unwrap());
    let git: BuildGitStatus = serde_json::from_value(json!({
        "changes": { "state": "ready", "totalFiles": 2, "files": [
            { "path": "crates/desktop/src/views/chat/composer.rs", "added": 12, "deleted": 3 },
            { "path": "crates/desktop/tests/composer_tests.rs", "added": 38, "deleted": 0 }
        ] },
        "pullRequest": { "state": "found", "pr": { "number": 491, "title": "fix(chat): composer upload send and IME double send", "url": "https://github.com/example/rushdino/pull/491",
            "state": "open", "isDraft": false, "mergeable": "mergeable", "headBranch": "build/fix-composer-upload-s1", "baseBranch": "dev",
            "checks": [ { "name": "web", "result": "passed", "startedAt": "2026-11-30T10:00:00Z", "completedAt": "2026-11-30T10:01:04Z" }, { "name": "rust", "result": "pending" } ],
            "reviews": [ { "author": "reviewer", "state": "approved" } ] } }
    })).unwrap();
    let page = &mut state.space_pages.build;
    page.loaded = true;
    page.repos = repos;
    page.sessions = sessions;
    page.selection = BuildSelection::Session("s1".to_owned());
    page.detail = Some(detail);
    page.thread = thread;
    page.git = Load::Ready(git);
    page.disk = Some(412 * 1024 * 1024);
    page.tree = Load::Ready(serde_json::from_value(json!({ "files": [
        "README.md", "AGENTS.md", "docs/features/spaces.md", "crates/desktop/src/views/chat/composer.rs", "crates/desktop/tests/composer_tests.rs", "crates/desktop/src/main.rs", "Cargo.toml"
    ] })).unwrap());
    page.processes = Load::Ready(serde_json::from_value(json!([
        { "id": "bp1", "name": "web tests", "command": "bun run --cwd web test", "state": "running", "startedAt": "2026-11-30T10:02:00Z" },
        { "id": "bp2", "command": "cargo check", "state": "exited", "exitCode": 0, "startedAt": "2026-11-30T09:50:00Z" }
    ])).unwrap());
    // The Overview's progress blocks, with the numbers of the overview route's sample answer.
    page.overview = Some(serde_json::from_value(json!({
        "running": [
            { "id": "t1", "title": "Disable send while an upload is pending", "status": "in_progress", "assignedAgent": "build-engineer", "threadId": "a" },
            { "id": "t5", "title": "Review the IME guard", "status": "review", "assignedAgent": "build-reviewer", "threadId": "b" }
        ],
        "progress": { "done": 5, "total": 9, "review": 1, "blocked": 0, "threadsOpen": 3 },
        "threads": [
            { "id": "a", "name": "Upload state", "description": "Keep send disabled until every attachment has uploaded; show progress in the chip.", "position": 0, "state": "moving", "done": 1, "total": 3,
              "tasks": [{ "id": "t1", "title": "Disable send while an upload is pending", "status": "in_progress", "assignedAgent": "build-engineer" }] },
            { "id": "b", "name": "IME composition", "description": "Ignore ⌘↵ while composing; cover Vietnamese and Japanese input in tests.", "position": 1, "state": "moving", "done": 2, "total": 3,
              "tasks": [{ "id": "t5", "title": "Review the IME guard", "status": "review", "assignedAgent": "build-reviewer" }] },
            { "id": "c", "name": "Ship", "description": "Open the PR to dev, wait for checks, then merge.", "position": 2, "state": "not_started", "done": 0, "total": 1, "tasks": [] }
        ],
        "other": { "state": "done", "done": 2, "total": 2, "tasks": [] }
    })).unwrap());
}

trait CloneJson {
    fn clone_json(&self) -> serde_json::Value;
}

impl CloneJson for rushdino_desktop::models::space_build::BuildSession {
    fn clone_json(&self) -> serde_json::Value {
        json!({
            "id": self.id, "title": self.title, "repoId": self.repo_id, "projectName": self.project_name,
            "repoPath": self.repo_path, "baseBranch": self.base_branch, "branchName": self.branch_name,
            "worktreePath": self.worktree_path, "conversationId": self.conversation_id, "missionId": self.mission_id,
            "status": self.status, "summary": self.summary, "createdAt": self.created_at, "updatedAt": self.updated_at,
            "activeRunId": self.active_run_id, "activeRunState": self.active_run_state,
        })
    }
}

fn setup_space_build_new(state: &mut AppState) {
    setup_space_build(state);
    state.space_pages.build.start_new(Some("r1".to_owned()));
}

fn setup_space_build_empty(state: &mut AppState) {
    setup_space_build(state);
    let page = &mut state.space_pages.build;
    page.repos.clear();
    page.sessions.clear();
    page.start_new(None);
}

fn setup_space_build_review(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::PendingCreate;
    setup_space_build_new(state);
    state.space_pages.build.review_pending = Some(PendingCreate {
        repo_id: "r1".to_owned(),
        title: "Fix it".to_owned(),
        message: "Fix it".to_owned(),
    });
}

fn setup_space_build_loading(state: &mut AppState) {
    setup_space_build_empty(state);
    state.space_pages.build.loaded = false;
}

fn setup_space_build_error(state: &mut AppState) {
    setup_space_build_empty(state);
    state.space_pages.build.error = Some("Could not load Build: the server answered 500.".to_owned());
}

fn setup_space_build_not_installed(state: &mut AppState) {
    setup_space_build(state);
    if let Some(build) = state.spaces.iter_mut().find(|s| s.id == "build") {
        build.installed = false;
        build.enabled = false;
    }
}

fn setup_space_build_off(state: &mut AppState) {
    setup_space_build(state);
    if let Some(build) = state.spaces.iter_mut().find(|s| s.id == "build") {
        build.enabled = false;
    }
}

fn setup_space_research(state: &mut AppState) {
    use rushdino_desktop::models::space_build::ThreadMessages;
    use rushdino_desktop::models::space_pages::Load;
    use rushdino_desktop::models::space_research::{ResearchExperimentDetail, ResearchPageData, ResearchProject, ResearchProjectDetail};
    state.active_section = NavSection::Spaces;
    state.space_pages.active = Some("research".to_owned());
    state.space_pages.spaces_loaded = true;
    let mut research = state.spaces[0].clone();
    research.id = "research".to_owned();
    research.screens[0].id = "research".to_owned();
    research.screens[0].label = "Research".to_owned();
    research.screens[0].route = "/spaces/research".to_owned();
    research.screens[0].icon = "search".to_owned();
    state.spaces.push(research);
    for (id, name) in [("research-lead", "Iguano"), ("research-experimenter", "Raptor"), ("research-scout", "Literature Scout")] {
        state.agents.push(fixture_agent(id, name, "Research team", None, false, None, None));
    }
    let experiment = |id: &str, parent: Option<&str>, title: &str, status: &str, success: Option<f64>, updated: &str| {
        json!({ "id": id, "projectId": "p1", "parentId": parent, "title": title, "hypothesis": "", "command": "",
            "baseBranch": "main", "branchName": format!("orx/{id}"), "conversationId": format!("c-{id}"),
            "missionId": format!("research-{id}"), "status": status, "summary": "",
            "metrics": success.map(|v| json!({ "success": v })).unwrap_or(json!({})), "runCount": 1,
            "createdAt": "2026-11-28T10:00:00Z", "updatedAt": updated })
    };
    let mut ask = experiment("ask-first", Some("baseline"), "Ask before irreversible steps", "running", Some(75.1), "2026-11-30T10:00:00Z");
    ask["hypothesis"] = json!("Bots that ask before deleting, pushing or paying keep task success 10+ points above the baseline over 40 sessions.");
    ask["command"] = json!("uv run eval.py --policy ask-first");
    ask["metrics"] = json!({ "success": 75.1, "questions": 1.8, "undo": 0.2 });
    ask["activeRunId"] = json!("run1");
    ask["activeRunState"] = json!("running");
    let mut baseline = experiment("baseline", None, "Baseline · no oversight", "frozen", Some(58.0), "2026-11-20T10:00:00Z");
    baseline["metrics"] = json!({ "success": 58.0, "questions": 0.0, "undo": 1.1 });
    let experiments = json!([
        baseline.clone(),
        ask.clone(),
        experiment("ask-uncertain", Some("ask-first"), "Ask only when uncertain", "planned", None, "2026-11-29T10:00:00Z"),
        experiment("short-memories", None, "Confirmable memories", "done", Some(66.9), "2026-11-25T10:00:00Z"),
        experiment("full-transcript", None, "Full transcript as context", "failed", None, "2026-11-24T10:00:00Z"),
    ]);
    let project = json!({ "id": "p1", "name": "Oversight study", "path": "/Users/operator/research/oversight", "defaultBranch": "main",
        "primaryMetric": "success", "experimentCount": 5, "liveRunCount": 2, "paperCount": 4, "createdAt": "", "updatedAt": "" });
    let runs = json!([
        { "id": "r1", "experimentId": "ask-first", "label": "r-0412", "backend": "modal", "status": "running", "sessionsDone": 26, "sessionsTotal": 40,
          "metrics": { "success": 75.1 }, "series": [60.0, 63.0, 66.0, 69.5, 71.0, 73.2, 74.0, 75.1], "createdAt": "", "updatedAt": "" },
        { "id": "r2", "experimentId": "ask-first", "label": "r-0409", "backend": "ssh", "status": "done", "sessionsDone": 40, "sessionsTotal": 40,
          "metrics": { "success": 71.8 }, "series": [], "createdAt": "", "updatedAt": "" },
        { "id": "r3", "experimentId": "ask-first", "label": "r-0402", "backend": "local", "status": "oom", "sessionsDone": 3, "sessionsTotal": 40,
          "metrics": {}, "series": [], "createdAt": "", "updatedAt": "" },
        { "id": "r4", "experimentId": "short-memories", "label": "r-0413", "backend": "local", "status": "queued", "sessionsDone": 0, "sessionsTotal": 40,
          "metrics": {}, "series": [], "createdAt": "", "updatedAt": "" }
    ]);
    let papers = json!([
        { "id": "pa1", "projectId": "p1", "experimentId": "ask-first", "title": "Agents that learn from feedback", "source": "arXiv 2026",
          "url": "https://arxiv.org/abs/2601.00001", "quote": "Asking before acting cut irreversible errors by half.", "createdAt": "" },
        { "id": "pa2", "projectId": "p1", "experimentId": "ask-first", "title": "Calibrated deferral in tool use", "source": "NeurIPS 2025", "url": null, "quote": "", "createdAt": "" }
    ]);
    let project_detail: ResearchProjectDetail = serde_json::from_value(json!({
        "project": project, "experiments": experiments, "runs": runs, "papers": papers
    })).unwrap();
    let detail: ResearchExperimentDetail = serde_json::from_value(json!({
        "experiment": ask, "project": project, "parent": baseline,
        "runs": [runs[0].clone(), runs[1].clone(), runs[2].clone()], "papers": papers,
        "teamMessages": [
            { "id": "t1", "from_agent": "research-lead", "to_agent": "main", "kind": "report", "created_at": "2026-11-30T09:42:00Z",
              "content": "Branched orx/ask-first from the baseline and found 2 supporting papers on alphaXiv. Hypothesis is on the right." },
            { "id": "t2", "from_agent": "research-experimenter", "to_agent": "main", "kind": "report", "created_at": "2026-11-30T09:50:00Z",
              "content": "Started run r-0412 on Modal · A10G. The local run ran out of memory, so I moved it." }
        ]
    })).unwrap();
    let mut thread = ThreadMessages::new("c-ask-first");
    thread.apply(serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "4",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "Test whether asking before irreversible steps beats the baseline. Keep it under 2 questions per session.", "created_at": "2026-11-30T09:40:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } },
            { "message": { "id": "m2", "role": "assistant", "content": "Ask-first is 17 points above the baseline so far, with 1.8 questions per session.", "created_at": "2026-11-30T09:55:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "2" } }
        ],
        "state": { "activeRun": { "id": "run1", "state": "running" }, "pendingInputRequests": [] }
    })).unwrap());
    state.space_pages.research = ResearchPageData {
        loaded: true,
        projects: vec![
            project_detail.project.clone(),
            serde_json::from_value::<ResearchProject>(json!({ "id": "p2", "name": "Memory recall eval", "experimentCount": 3 })).unwrap(),
            serde_json::from_value::<ResearchProject>(json!({ "id": "p3", "name": "Reproduce: Agents that learn", "experimentCount": 1 })).unwrap(),
        ],
        project: Load::Ready(project_detail),
        chosen_experiment: Some("ask-first".to_owned()),
        experiment: Some(detail),
        thread,
        ..Default::default()
    };
}

fn setup_space_research_empty(state: &mut AppState) {
    setup_space_research(state);
    state.space_pages.research = rushdino_desktop::models::space_research::ResearchPageData { loaded: true, ..Default::default() };
}

fn setup_space_research_no_experiment(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::Load;
    setup_space_research(state);
    let page = &mut state.space_pages.research;
    page.chosen_experiment = None;
    page.experiment = None;
    page.thread = Default::default();
    if let Load::Ready(detail) = &mut page.project {
        detail.experiments.clear();
        detail.runs.clear();
    }
}

fn setup_space_research_loading(state: &mut AppState) {
    setup_space_research_empty(state);
    state.space_pages.research.loaded = false;
}

fn setup_space_research_error(state: &mut AppState) {
    setup_space_research_empty(state);
    state.space_pages.research.error = Some("Could not load Research: the server answered 500.".to_owned());
}

fn setup_space_research_form(state: &mut AppState) {
    setup_space_research(state);
    state.space_pages.research.start_new_experiment(Some("ask-first".to_owned()));
}

fn setup_space_research_view(state: &mut AppState, view: rushdino_desktop::models::space_research::ResearchView) {
    setup_space_research(state);
    state.space_pages.research.show_view(view);
}

fn setup_space_research_compare(state: &mut AppState) {
    setup_space_research_view(state, rushdino_desktop::models::space_research::ResearchView::Compare);
}

fn setup_space_research_literature(state: &mut AppState) {
    setup_space_research_view(state, rushdino_desktop::models::space_research::ResearchView::Literature);
}

fn setup_space_research_compute(state: &mut AppState) {
    setup_space_research_view(state, rushdino_desktop::models::space_research::ResearchView::Compute);
}

fn setup_space_research_not_installed(state: &mut AppState) {
    setup_space_research(state);
    state.spaces.retain(|s| s.id != "research");
}

fn setup_space_research_off(state: &mut AppState) {
    setup_space_research(state);
    if let Some(space) = state.spaces.iter_mut().find(|s| s.id == "research") {
        space.enabled = false;
    }
}

fn office_space(state: &mut AppState) {
    state.active_section = NavSection::Spaces;
    state.space_pages.active = Some("office".to_owned());
    state.space_pages.spaces_loaded = true;
    let mut office = state.spaces[0].clone();
    office.id = "office".to_owned();
    office.screens[0].id = "office".to_owned();
    office.screens[0].label = "Office".to_owned();
    office.screens[0].route = "/spaces/office".to_owned();
    office.screens[0].icon = "briefcase".to_owned();
    state.spaces.push(office);
}

fn office_pages() -> Vec<rushdino_desktop::models::space_office::PageSummary> {
    let page = |id: &str, parent: Option<&str>, section: &str, title: &str, trashed: bool, updated: &str| {
        json!({ "id": id, "parentId": parent, "section": section, "title": title, "trashed": trashed,
            "createdBy": "main", "createdAt": "2026-11-20T09:00:00Z", "updatedAt": updated })
    };
    serde_json::from_value(json!([
        page("product", None, "team", "Product", false, "2026-11-30T08:00:00Z"),
        page("notes", Some("product"), "team", "Release notes 0.9.2", false, "2026-12-01T09:58:00Z"),
        page("roadmap", Some("product"), "team", "Roadmap Q1 2027", false, "2026-11-29T15:00:00Z"),
        page("meetings", Some("product"), "team", "Meeting notes", false, "2026-11-28T10:00:00Z"),
        page("sync25", Some("meetings"), "team", "Weekly sync · 25 Nov", false, "2026-11-25T11:00:00Z"),
        page("sync18", Some("meetings"), "team", "Weekly sync · 18 Nov", false, "2026-11-18T11:00:00Z"),
        page("marketing", None, "team", "Marketing", false, "2026-11-27T10:00:00Z"),
        page("hiring", None, "team", "Hiring", false, "2026-11-26T10:00:00Z"),
        page("blog", None, "private", "Blog · Team bot", false, "2026-11-30T19:00:00Z"),
        page("reels", None, "private", "Reels script", false, "2026-11-24T10:00:00Z"),
        page("reading", None, "private", "Reading list", false, "2026-11-22T10:00:00Z"),
        page("old", None, "private", "Old launch plan", true, "2026-11-10T10:00:00Z"),
    ]))
    .unwrap()
}

fn setup_space_office(state: &mut AppState) {
    use rushdino_desktop::models::space_build::ThreadMessages;
    use rushdino_desktop::models::space_office::{OfficePageData, OfficeView, Page};
    use rushdino_desktop::models::space_pages::Load;
    office_space(state);
    let page: Page = serde_json::from_value(json!({
        "id": "notes", "parentId": "product", "section": "team", "title": "Release notes 0.9.2", "trashed": false,
        "createdBy": "main", "createdAt": "2026-11-30T09:00:00Z", "updatedAt": "2026-12-01T09:58:00Z",
        "conversationId": "c-notes",
        "properties": { "status": "in_review", "owner": "main", "tags": ["Release", "Web app"], "shipDate": "2026-12-02" },
        "blocks": [
            { "id": "b1", "type": "callout", "text": "Draft by Dino from 14 PRs since 0.9.1. Ask on the right for a second pass." },
            { "id": "b2", "type": "heading", "text": "What's new" },
            { "id": "b3", "type": "text", "text": "The interface was rebuilt from scratch. Home is where you talk with the whole bot team, and every bot has its own panel for current work and setup." },
            { "id": "b4", "type": "text", "text": "The new Board shows at a glance what is waiting on you, what is running and what is done." },
            { "id": "b5", "type": "heading", "text": "Before shipping" },
            { "id": "b6", "type": "todo", "text": "Check the changelog links", "checked": true },
            { "id": "b7", "type": "todo", "text": "Ask Design for the hero image", "checked": false },
            { "id": "b8", "type": "table", "text": "", "table": {
                "name": "Changes", "view": "table", "groupBy": null,
                "columns": [ { "id": "c1", "name": "Change" }, { "id": "c2", "name": "Area" }, { "id": "c3", "name": "Status" } ],
                "rows": [
                    { "id": "r1", "cells": { "c1": "Home chat with the team", "c2": "Web app", "c3": "Done" } },
                    { "id": "r2", "cells": { "c1": "Board view", "c2": "Web app", "c3": "Done" } },
                    { "id": "r3", "cells": { "c1": "Spaces in the desktop app", "c2": "Desktop", "c3": "In progress" } }
                ] } }
        ]
    }))
    .unwrap();
    let mut thread = ThreadMessages::new("c-notes");
    thread.apply(serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "3",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "Write the 0.9.2 release notes in a friendly tone", "created_at": "2026-12-01T09:40:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } },
            { "message": { "id": "m2", "role": "assistant", "content": "I drafted *What's new* and a **Changes** table. Want me to add a line about Spaces?",
                "tool_calls": [ { "id": "t1", "name": "office_read_page", "arguments": {} } ], "created_at": "2026-12-01T09:55:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "2" } }
        ],
        "state": { "pendingInputRequests": [] }
    })).unwrap());
    state.space_pages.office = OfficePageData {
        loaded: true,
        pages: office_pages(),
        view: OfficeView::Page,
        open_id: Some("notes".to_owned()),
        page: Load::Ready(page),
        thread,
        ..Default::default()
    };
}

/// The `/` menu open on a new block after the first heading, filtered by "t".
fn setup_space_office_slash(state: &mut AppState) {
    use rushdino_desktop::models::space_office::Block;
    use rushdino_desktop::models::space_pages::Load;
    setup_space_office(state);
    if let Load::Ready(page) = &mut state.space_pages.office.page {
        let at = page.blocks.iter().position(|b| b.id == "b2").map_or(0, |i| i + 1);
        page.blocks.insert(at, Block { id: "b9".to_owned(), kind: "text".to_owned(), text: "/t".to_owned(), ..Default::default() });
    }
    state.space_pages.office.slash = Some(("b9".to_owned(), 0));
}

/// The page cut to its callout and table, so the table shows without scrolling.
fn setup_space_office_table(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::Load;
    setup_space_office(state);
    if let Load::Ready(page) = &mut state.space_pages.office.page {
        page.blocks.retain(|b| b.id == "b1" || b.id == "b8");
    }
}

fn setup_space_office_board(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::Load;
    setup_space_office_table(state);
    if let Load::Ready(page) = &mut state.space_pages.office.page
        && let Some(table) = page.blocks.iter_mut().find_map(|b| b.table.as_mut())
    {
        table.view = "board".to_owned();
        table.group_by = Some("c3".to_owned());
    }
}

fn setup_space_office_home(state: &mut AppState) {
    setup_space_office(state);
    state.space_pages.office.view = rushdino_desktop::models::space_office::OfficeView::Home;
}

fn setup_space_office_trash(state: &mut AppState) {
    setup_space_office(state);
    state.space_pages.office.view = rushdino_desktop::models::space_office::OfficeView::Trash;
}

fn setup_space_office_empty(state: &mut AppState) {
    office_space(state);
    state.space_pages.office = rushdino_desktop::models::space_office::OfficePageData { loaded: true, ..Default::default() };
}

fn setup_space_office_loading(state: &mut AppState) {
    setup_space_office_empty(state);
    state.space_pages.office.loaded = false;
}

fn setup_space_office_error(state: &mut AppState) {
    setup_space_office_empty(state);
    state.space_pages.office.error = Some("Could not load Office: the server answered 500.".to_owned());
}

fn setup_space_office_not_installed(state: &mut AppState) {
    setup_space_office(state);
    state.spaces.retain(|s| s.id != "office");
}

fn setup_space_office_off(state: &mut AppState) {
    setup_space_office(state);
    if let Some(space) = state.spaces.iter_mut().find(|s| s.id == "office") {
        space.enabled = false;
    }
}

// ---- Design --------------------------------------------------------------------------------

const DESIGN_HERO: &str = r#"<!doctype html><html><head><meta name="frame-size" content="1440x900">
<style>body{margin:0;font-family:-apple-system,Helvetica,sans-serif;background:#0f1218;color:#f3f5f8}
nav{display:flex;align-items:center;gap:32px;padding:28px 72px;font-size:18px;color:#aab3c2}
nav b{color:#fff;font-size:22px;margin-right:auto}
section{padding:120px 72px}
h1{font-size:88px;line-height:1.02;margin:0 0 28px;letter-spacing:-2px;max-width:900px}
p{font-size:26px;color:#aab3c2;max-width:760px;margin:0 0 44px}
a.cta{display:inline-block;background:#3d7dff;color:#fff;padding:20px 34px;border-radius:14px;font-size:22px;text-decoration:none}
.card{position:absolute;right:96px;top:250px;width:420px;height:460px;border-radius:28px;background:linear-gradient(160deg,#3d7dff,#8f5cff)}</style>
</head><body>
<nav aria-label="Nav"><b>RushDino</b><a>Docs</a><a>Pricing</a><a>Sign in</a></nav>
<section data-name="Hero"><h1>Bots that ship while you sleep</h1><p>Give the team a goal; Main splits it, the bots do it, and you review.</p><a class="cta">Start free</a></section>
<div class="card" data-name="Shot"></div>
</body></html>"#;

const DESIGN_PRICING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="720" viewBox="0 0 1440 720">
<rect width="1440" height="720" fill="#f6f7fb"/>
<text x="72" y="120" font-family="Helvetica" font-size="56" font-weight="700" fill="#0f1218">Pricing</text>
<g data-name="Plans">
<rect id="Free" x="72" y="190" width="400" height="440" rx="24" fill="#ffffff" stroke="#dde1ea"/>
<rect id="Team" x="520" y="190" width="400" height="440" rx="24" fill="#3d7dff" opacity="0.95"/>
<rect id="Studio" x="968" y="190" width="400" height="440" rx="24" fill="#ffffff" stroke="#dde1ea"/>
<text x="112" y="260" font-family="Helvetica" font-size="30" fill="#0f1218">Free</text>
<text x="560" y="260" font-family="Helvetica" font-size="30" fill="#ffffff">Team</text>
<text x="1008" y="260" font-family="Helvetica" font-size="30" fill="#0f1218">Studio</text>
</g>
<circle cx="1320" cy="96" r="24" fill="#8f5cff"/>
</svg>"##;

const DESIGN_MOBILE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="390" height="844">
<rect width="390" height="844" fill="#0f1218"/>
<text x="24" y="120" font-family="Helvetica" font-size="34" font-weight="700" fill="#ffffff">Good morning</text>
<rect data-name="Card" x="24" y="160" width="342" height="200" rx="20" fill="#3d7dff"/>
</svg>"##;

fn design_frames() -> [(&'static str, &'static str, &'static str); 3] {
    [("Landing/hero.html", "html", DESIGN_HERO), ("Landing/pricing.svg", "svg", DESIGN_PRICING), ("Mobile/home.svg", "svg", DESIGN_MOBILE)]
}

fn design_detail() -> rushdino_desktop::models::space_design::DesignFileDetail {
    let frame = |path: &str, page: &str, name: &str, kind: &str, bytes: usize| {
        json!({ "path": path, "page": page, "name": name, "kind": kind, "bytes": bytes, "modifiedAt": "2026-12-01T09:50:00Z" })
    };
    serde_json::from_value(json!({
        "file": { "id": "landing", "name": "Landing", "path": "~/Designs/landing", "conversationId": "c-design", "missionId": "design-landing" },
        "pages": [
            { "folder": "Landing", "name": "Landing", "frames": [
                frame("Landing/hero.html", "Landing", "hero", "html", DESIGN_HERO.len()),
                frame("Landing/pricing.svg", "Landing", "pricing", "svg", DESIGN_PRICING.len()) ] },
            { "folder": "Mobile", "name": "Mobile", "frames": [ frame("Mobile/home.svg", "Mobile", "home", "svg", DESIGN_MOBILE.len()) ] }
        ],
        "folderError": null
    }))
    .unwrap()
}

/// The fixture frames drawn once by the real sandboxed renderer before the scenes run.
static DESIGN_IMAGES: std::sync::OnceLock<Vec<(String, rushdino_desktop::models::space_design::FrameImage)>> = std::sync::OnceLock::new();

fn render_design_images(cx: &mut VisualTestAppContext) {
    use rushdino_desktop::models::space_design::{FrameImage, FrameKind, frame_key, parse_frame};
    let detail = design_detail();
    let frames: Vec<_> = detail.pages.iter().flat_map(|p| p.frames.clone()).collect();
    let mut pending = Vec::new();
    for frame in &frames {
        let content = design_frames().iter().find(|(p, _, _)| *p == frame.path).unwrap().2;
        let size = parse_frame(content, frame.kind).size;
        let html = match frame.kind {
            FrameKind::Html => content.to_owned(),
            FrameKind::Svg => rushdino_desktop::frame_render::svg_page(content, size.width, size.height),
        };
        let rx = cx.update(|_| rushdino_desktop::frame_render::render_html(&html, size.width, size.height));
        pending.push((frame_key(frame), rx));
    }
    let mut done = Vec::new();
    for _ in 0..400 {
        cx.run_until_parked();
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSDate, NSRunLoop};
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
        }
        pending.retain_mut(|(key, rx)| match rx.try_recv() {
            Ok(Some(result)) => {
                let image = match result {
                    Ok(png) => FrameImage::Ready(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png))),
                    Err(err) => FrameImage::Failed(err),
                };
                done.push((key.clone(), image));
                false
            }
            Ok(None) => true,
            Err(_) => false,
        });
        if pending.is_empty() {
            break;
        }
    }
    if !pending.is_empty() {
        eprintln!("WARNING: {} design frames were not drawn in time", pending.len());
    }
    let _ = DESIGN_IMAGES.set(done);
}

fn design_space(state: &mut AppState) {
    state.active_section = NavSection::Spaces;
    state.space_pages.active = Some("design".to_owned());
    state.space_pages.spaces_loaded = true;
    let mut design = state.spaces[0].clone();
    design.id = "design".to_owned();
    design.screens[0].id = "design".to_owned();
    design.screens[0].label = "Design".to_owned();
    design.screens[0].route = "/spaces/design".to_owned();
    design.screens[0].icon = "palette".to_owned();
    state.spaces.push(design);
}

fn setup_space_design(state: &mut AppState) {
    use rushdino_desktop::models::space_build::ThreadMessages;
    use rushdino_desktop::models::space_design::{DesignFile, DesignPageData, FrameContent, frame_key, parse_frame};
    use rushdino_desktop::models::space_pages::Load;
    design_space(state);
    let detail = design_detail();
    let mut data = DesignPageData {
        files_loaded: true,
        files: vec![
            detail.file.clone(),
            serde_json::from_value::<DesignFile>(json!({ "id": "brand", "name": "Brand kit", "path": "~/Designs/brand" })).unwrap(),
        ],
        selected_frame: Some("Landing/hero.html".to_owned()),
        zoom: 0.4,
        ..Default::default()
    };
    for page in &detail.pages {
        for frame in &page.frames {
            let content = design_frames().iter().find(|(p, _, _)| *p == frame.path).unwrap().2;
            data.frames.insert(frame_key(frame), FrameContent::Ready { content: content.to_owned(), parsed: parse_frame(content, frame.kind) });
        }
    }
    for (key, image) in DESIGN_IMAGES.get().into_iter().flatten() {
        data.images.insert(key.clone(), image.clone());
    }
    data.detail = Load::Ready(detail);
    let mut thread = ThreadMessages::new("c-design");
    thread.apply(serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "3",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "[Design file: Landing | Folder: ~/Designs/landing | Page: Landing | Frame: Landing/hero.html | Mission: design-landing]\n\nDraw a dark hero for the landing page with one call to action", "created_at": "2026-12-01T09:40:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } },
            { "message": { "id": "m2", "role": "assistant", "content": "Drew **hero** at 1440 × 900 following DESIGN.md: dark surface, one blue call to action. Want a light variant next to it?",
                "tool_calls": [ { "id": "t1", "name": "file_read", "arguments": {} }, { "id": "t2", "name": "file_write", "arguments": {} } ], "created_at": "2026-12-01T09:48:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "2" } }
        ],
        "state": { "pendingInputRequests": [] }
    })).unwrap());
    data.thread = thread;
    state.space_pages.design = data;
}

/// A layer inside the SVG pricing frame: the inspector shows its declared attributes.
fn setup_space_design_layer(state: &mut AppState) {
    setup_space_design(state);
    state.space_pages.design.select_layer("Landing/pricing.svg", "2.1");
}

fn setup_space_design_mobile(state: &mut AppState) {
    setup_space_design(state);
    state.space_pages.design.select_page(Some("Mobile".to_owned()));
    state.space_pages.design.zoom = 0.75;
}

/// Main working, with a question waiting and a send that failed.
fn setup_space_design_working(state: &mut AppState) {
    setup_space_design(state);
    let page = &mut state.space_pages.design;
    page.thread.apply(serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "4",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "Try a light version of the hero", "created_at": "2026-12-01T10:00:00Z" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } }
        ],
        "state": {
            "activeRun": { "id": "run-1", "state": "running" },
            "pendingInputRequests": [ { "requestId": "q1", "conversationId": "c-design", "runId": "run-1", "payload": { "spec": {
                "title": "Keep the blue call to action in the light version?",
                "fields": [ { "name": "choice", "label": "Call to action", "type": "radio", "required": true,
                    "options": [ { "label": "Keep blue", "value": "blue" }, { "label": "Use black", "value": "black" } ] } ] } } } ]
        }
    })).unwrap());
    page.send_error = Some("Design Space is turned off. Turn it on in Spaces to send or open files.".to_owned());
}

/// A frame over 2 MB and one the server refused, next to a drawn one.
fn setup_space_design_notices(state: &mut AppState) {
    use rushdino_desktop::models::space_design::{FrameContent, frame_key};
    use rushdino_desktop::models::space_pages::Load;
    setup_space_design(state);
    let page = &mut state.space_pages.design;
    if let Load::Ready(detail) = &mut page.detail {
        detail.pages[0].frames[0].bytes = 3 * 1024 * 1024;
        let key = frame_key(&detail.pages[0].frames[1]);
        page.frames.insert(key, FrameContent::Failed);
    }
    page.selected_frame = None;
}

fn setup_space_design_no_frames(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::Load;
    setup_space_design(state);
    let page = &mut state.space_pages.design;
    if let Load::Ready(detail) = &mut page.detail {
        detail.pages.clear();
    }
    page.thread = Default::default();
}

fn setup_space_design_folder_error(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::Load;
    setup_space_design_no_frames(state);
    if let Load::Ready(detail) = &mut state.space_pages.design.detail {
        detail.folder_error = Some("The folder ~/Designs/landing was moved or removed.".to_owned());
    }
}

fn setup_space_design_empty(state: &mut AppState) {
    design_space(state);
    state.space_pages.design = rushdino_desktop::models::space_design::DesignPageData { files_loaded: true, ..Default::default() };
}

fn setup_space_design_register_error(state: &mut AppState) {
    setup_space_design_empty(state);
    state.space_pages.design.register_error = Some("That folder is your home folder; pick a folder inside it.".to_owned());
}

fn setup_space_design_loading(state: &mut AppState) {
    design_space(state);
    state.space_pages.design = Default::default();
}

fn setup_space_design_error(state: &mut AppState) {
    setup_space_design_empty(state);
    state.space_pages.design.files_error = Some("Could not load design files: the server answered 500.".to_owned());
}

fn setup_space_design_file_error(state: &mut AppState) {
    use rushdino_desktop::models::space_pages::Load;
    setup_space_design(state);
    state.space_pages.design.detail = Load::Failed("The design file landing was not found.".to_owned());
}

fn setup_space_design_not_installed(state: &mut AppState) {
    setup_space_design(state);
    state.spaces.retain(|s| s.id != "design");
}

fn setup_space_design_off(state: &mut AppState) {
    setup_space_design(state);
    if let Some(space) = state.spaces.iter_mut().find(|s| s.id == "design") {
        space.enabled = false;
    }
}
