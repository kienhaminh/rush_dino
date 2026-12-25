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
    AnyView, AnyWindowHandle, AppContext as _, Entity, Modifiers, VisualTestAppContext, point, px,
    size,
};
use gpui_component::Root;
use rushdino_desktop::assets::RushAssets;
use serde_json::json;

use rushdino_desktop::client::connect_code::ConnectCode;
use rushdino_desktop::client::state_transfer::{
    HandOver, HandOverState, Manifest, MoveFailure, MoveReport, Progress, Step,
};
use rushdino_desktop::client::{SavedServers, ServerKind, ServerProfile};
use rushdino_desktop::models::brain::{
    BrainChange, BrainData, BrainLoad, CalibrationSummary, DerivedRecord, DreamHealthDigest,
    GuidanceEffect, LearningAgendaItem, PinnedInstruction, ResearchBrief, ResearchSource, SimEntry,
    SkillProposal, SkillRecord, SkillUser, UndoState,
};
use rushdino_desktop::models::cursors::{Change, ChangeVerb};
use rushdino_desktop::models::{
    AgentMood, AgentSummary, AvailableModel, BotTask, BotTelegramStatus, ChatMessage, ChatRole,
    CliModelEntry, CliProviderStatus, CliSignInSession, ConversationRun, ConversationState,
    ConversationSummary, HealthResponse, InputRequest, LocalCliSummary, ProviderProfileSummary,
    QuotaCredits, QuotaWindow, SubscriptionMetrics, SystemCapabilitiesResponse, TeamMessage,
    ToolCall,
};
use rushdino_desktop::shell::RootShell;
use rushdino_desktop::state::{
    ActiveServerInfo, AppState, NavSection, ServerStatus, SettingsSectionKind, TransferServer,
};
use rushdino_desktop::theme::{self, AppearancePreference};
use rushdino_desktop::vibrancy::{self, Backdrop};
use rushdino_desktop::views::file_page::snapshot::{
    self as page_snapshot, Contents as FileContents,
};
use rushdino_desktop::views::settings::snapshot::{
    self as settings_snapshot, ConnectorPanel, ExportChatsShown, MoveDataFixture, MoveDataShown,
    ServerAuth, SettingsFixture,
};
use rushdino_desktop::views::{
    board::pull_request_snapshot, channels::snapshot as channels_snapshot,
    chat::dev::snapshot as dev_snapshot, chat::routines::snapshot as routines_snapshot,
    chat::telegram::snapshot as telegram_snapshot, connect::snapshot as connect_snapshot,
    github_sign_in::snapshot as github_sign_in_snapshot, groups::snapshot as groups_snapshot,
};
use rushdino_desktop::{dev_state, fonts, fonts::UI_FONT_FAMILY};

#[path = "capture_ui/canvas/mod.rs"]
mod canvas;
#[path = "capture_ui/file_page.rs"]
mod file_page;
mod gallery;
#[path = "capture_ui/glass.rs"]
mod glass;
#[path = "capture_ui/media.rs"]
mod media;
#[path = "capture_ui/menu_bar.rs"]
mod menu_bar;
#[path = "capture_ui/song.rs"]
mod song;
#[path = "capture_ui/team.rs"]
mod team;

const LARGE: (f32, f32) = (1240.0, 820.0);
const SMALL: (f32, f32) = (960.0, 680.0);

/// Scenes captured on a plain frame too, as Windows, Linux, full screen and Reduce transparency
/// draw it.
const ON_OPAQUE: [&str; 2] = ["home", "board"];
const OPAQUE: &str = "_opaque";

/// A click point in window coordinates, given the window's width and height, so
/// right- and bottom-anchored controls stay hit. (Pages run to the window's top edge.)
type ClickAt = fn(f32, f32) -> (f32, f32);

/// The app sidebar header's Hide sidebar, Search and New chat buttons (centres; header row 46 px).
const HIDE_SIDEBAR: f32 = 214.0;
const SIDEBAR_SEARCH: f32 = 204.0;

/// The width the app sidebar takes at window width `w`: 256 px, but none below 1000 px, where it
/// hides itself.
fn side_width(w: f32) -> f32 {
    if w < 1000.0 { 0.0 } else { 296.0 }
}

/// Where Settings' work area starts: right after the app sidebar (it has no sidebar of its own).
fn page_x0(w: f32) -> f32 {
    side_width(w)
}

/// Centre of Brain's tab `index` (Memory, Skills, Learning) in the header row: after the app
/// sidebar, or after the notch when it is hidden.
fn tab_x(w: f32, index: usize) -> f32 {
    let first = if side_width(w) > 0.0 {
        side_width(w) + 112.0
    } else {
        221.0
    };
    first + [0.0, 72.0, 144.0][index]
}

/// Centre of Learning's section `index` (Health, Agenda, Research) in the second row.
fn sub_x(w: f32, index: usize) -> f32 {
    side_width(w) + 55.0 + [0.0, 60.0, 129.0][index]
}

/// How far a point right of the old 48 px icon rail moved with the app sidebar.
fn shift(w: f32) -> f32 {
    side_width(w) - 48.0
}

/// The window point of a scene's click.
fn window_point(click: ClickAt, width: f32, height: f32) -> gpui::Point<gpui::Pixels> {
    let (x, y) = click(width, height);
    point(px(x), px(y))
}

/// Scenes whose steps must end where they started (a blocked key, or search opened, cleared
/// and hidden again), so no "no visible effect" warning for them.
const EXPECTED_NO_EFFECT: &[&str] = &[
    "server_connect_first_run_escape",
    "telegram_dialog_busy_escape",
    "telegram_dialog_overview_enter",
    "brain_search_hidden",
];

/// The inspector's "Model" row.
const SETUP_MODEL: ClickAt = |w, _| (w - 80.0, 691.0);

/// The composer's text area, above the window's bottom edge.
const COMPOSER: ClickAt = |w, h| (w / 2.0 - 40.0, h - 85.0);

struct Scene {
    name: &'static str,
    setup: fn(&mut AppState),
    /// Also capture at [`SMALL`].
    small: bool,
    /// Hover a label to reveal a control before clicking.
    hover: Option<ClickAt>,
    /// Hover after all interaction steps, to capture a tooltip.
    final_hover: Option<ClickAt>,
    /// Simulated click that opens view-local UI (drawer, overlay) before the capture.
    click: Option<ClickAt>,
    /// Further clicks after the first, each settled before the next.
    more_clicks: &'static [ClickAt],
    /// Keystrokes sent last (`simulate_keystrokes` syntax, e.g. `"escape"`).
    keys: Option<&'static str>,
    /// Text typed into the focused field after the clicks, before `keys`.
    text: Option<&'static str>,
}

const fn scene(name: &'static str, setup: fn(&mut AppState), small: bool) -> Scene {
    Scene {
        name,
        setup,
        small,
        hover: None,
        final_hover: None,
        click: None,
        more_clicks: &[],
        keys: None,
        text: None,
    }
}

/// A page a bot wrote, for the scenes of its history.
const REVENUE_PAGE: &str = r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Revenue</title>
<style>
  body { font: 15px/1.5 system-ui; margin: 40px }
  .card { border-radius: 14px; padding: 20px; background: #f5f5f8 }
</style>
<h1>Revenue, Q4</h1>
<div class="card" id="total"></div>
<script>
  const months = { Oct: 412, Nov: 398, Dec: 430 };
  const total = Object.values(months).reduce((a, b) => a + b);
  document.getElementById("total").textContent = `$${total}k`;
</script>
"#;

/// What the page held after each save, newest first.
fn page_versions() -> Vec<rushdino_desktop::models::spaces::PageVersion> {
    use rushdino_desktop::models::spaces::{PageVersion, SavedBy};
    let bot = |id: &str| SavedBy::Bot(id.to_owned());
    [
        (bot("architect"), 4),
        (SavedBy::You, 26),
        (bot("architect"), 60 * 3),
        (bot("main"), 60 * 30),
        (SavedBy::Elsewhere, 60 * 24 * 6),
    ]
    .into_iter()
    .enumerate()
    .map(|(ix, (by, minutes))| PageVersion {
        id: ix.to_string(),
        saved_at: (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339(),
        by,
        size: 640,
    })
    .collect()
}

/// A document long enough to show an outline, with the blocks a team's notes use.
const LAUNCH_NOTES: &str = "# Launch notes

The team will publish the new workspace on Friday. Everything below is agreed; **open questions** are at the end.

## Review checklist

- [x] Review the desktop layout
- [x] Confirm the publishing date
- [ ] Record the short tour

## Schedule

| Day | What | Who |
| --- | --- | --- |
| Wednesday | Freeze the copy | Architect |
| Thursday | Render the film | Build Lead |
| Friday | Publish | Dino |

## How it ships

Run the release from a clean checkout:

```sh
scripts/release.sh --dmg
```

> The old build stays up until the new one has answered for an hour.

### If something goes wrong

Roll back first, then look for the cause.

## Open questions

1. Who writes the reply to early users?
2. Does the tour need captions?";

const fn click_scene(name: &'static str, setup: fn(&mut AppState), click: ClickAt) -> Scene {
    Scene {
        name,
        setup,
        small: false,
        hover: None,
        final_hover: None,
        click: Some(click),
        more_clicks: &[],
        keys: None,
        text: None,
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
        hover: None,
        final_hover: None,
        click,
        more_clicks,
        keys,
        text: None,
    }
}

fn scenes() -> Vec<Scene> {
    vec![
        // Home (chat): bot list, transcript, inspector, composer.
        scene("home", setup_home, true),
        // Widgets a bot got partly wrong: each mistake costs only its own part.
        scene("home_widgets", setup_home_widgets, false),
        scene("home_widgets_data", setup_home_widgets_data, false),
        Scene {
            final_hover: Some(CREATE_ROUTINE),
            ..scene("home_routine_hover", setup_home, false)
        },
        Scene {
            final_hover: Some(|w, _| (w - 195.0, 460.0)),
            ..scene("home_routine_label", setup_home, false)
        },
        // Keep all 16 peers visible even on displays that cap offscreen window height.
        scene("avatar_roster", setup_avatar_roster::<0>, false),
        scene("avatar_roster_more", setup_avatar_roster::<8>, false),
        scene(
            "avatar_hover",
            |state| {
                setup_avatar_roster::<0>(state);
                state.agents[0].avatar =
                    Some(json!({"shape": "triangle", "color": "green", "expression": "happy"}));
            },
            false,
        ),
        click_scene("avatar_picker", setup_avatar_roster::<0>, |w, _| {
            (w - 200.0, 155.0)
        }),
        Scene {
            // The first quota ring in the sidebar footer (scene name kept from the rail).
            final_hover: Some(|_, h| (24.0, h - 22.0)),
            ..scene(
                "rail_codex_credits",
                |state| {
                    setup_home(state);
                    state.subscriptions[0].windows[0].used_percent = 100.0;
                },
                false,
            )
        },
        // Footer quota rings in each tone: fine, pace, low, exhausted. Windows are placed
        // relative to the wall clock so each ring's tone is stable whenever it is rendered.
        scene("quota_footer_states", setup_quota_states, false),
        // One provider exhausted: Dino (on the default connection) and a pinned bot carry the
        // clock badge on their roster avatars; the Claude-pinned bot and API-key bots do not.
        scene(
            "quota_footer_exhausted_bots",
            setup_quota_exhausted_bots,
            false,
        ),
        Scene {
            // The second ring (running out before the reset): card with the run-out line.
            final_hover: Some(|_, h| (56.0, h - 22.0)),
            ..scene("quota_footer_pace_card", setup_quota_states, false)
        },
        // Footer update button and its popover (fixture state, no network).
        scene("updates_button", setup_updates_button, false),
        scene("updates_two", setup_updates_two, false),
        scene("updates_app_bound", setup_updates_app_bound, false),
        scene("updates_hosted", setup_updates_hosted, false),
        scene("updates_hosted_deploy", setup_updates_hosted_deploy, false),
        scene(
            "updates_hosted_deploy_new",
            setup_updates_hosted_deploy_new,
            false,
        ),
        scene("updates_hosted_only", setup_updates_hosted_only, false),
        scene("updates_hosted_busy", setup_updates_hosted_busy, false),
        scene(
            "updates_uptodate_hosted",
            setup_updates_uptodate_hosted,
            false,
        ),
        scene("updates_mismatch", setup_updates_mismatch, false),
        scene("updates_server_behind", setup_updates_server_behind, false),
        scene(
            "updates_server_behind_managed",
            setup_updates_server_behind_managed,
            false,
        ),
        scene(
            "updates_server_behind_updating",
            setup_updates_server_behind_updating,
            false,
        ),
        scene("updates_installing", setup_updates_installing, false),
        scene("updates_failed", setup_updates_failed, false),
        scene("updates_uptodate", setup_updates_uptodate, false),
        scene("home_empty", setup_home_empty, false),
        scene("home_tools", setup_home_tools, false),
        scene("home_team_replies", setup_home_team_replies, false),
        // A lead bot's chat while its team works: one line per stretch of bot messages, in the
        // header of the reply it led to.
        scene("home_team_traffic", setup_home_team_traffic, false),
        // The 21:50 reply's team line opened: each message, who to whom, and its first line.
        click_scene("home_team_traffic_open", setup_home_team_traffic, |_, _| {
            (560.0, 472.0)
        }),
        // The composer: focused with one line typed, and grown with several lines.
        Scene {
            text: Some("Kiểm tra lại PR #522 rồi báo anh nhé"),
            ..click_scene("composer_typed", setup_home, COMPOSER)
        },
        Scene {
            text: Some(
                "Anh cần em làm 3 việc:\n1. Merge PR #522 vào dev\n2. Cập nhật bản Mac\n3. Báo lại khi xong",
            ),
            ..click_scene("composer_long", setup_home, COMPOSER)
        },
        scene("home_table", setup_home_table, false),
        scene("home_table_wide", setup_home_table_wide, false),
        Scene {
            final_hover: Some(|w, _| (w / 2.0, 420.0)),
            ..scene("home_table_wide_hover", setup_home_table_wide, false)
        },
        // The button at the end of the cut-off table's header opens it whole.
        Scene {
            small: true,
            ..click_scene("home_table_whole", setup_home_table_wide, |w, _| {
                if w < 1000.0 {
                    (w - 376.0, 249.0)
                } else {
                    (w - 384.0, 257.0)
                }
            })
        },
        scene("home_table_long", setup_home_table_long, false),
        scene("home_data", setup_home_data, false),
        // A research reply: a two-column table, then sources as links on lines of their own.
        scene("home_sources", setup_home_sources, false),
        // Web images are never fetched: a standalone one is a card, an inline one a link.
        scene("home_web_image", setup_home_web_image, false),
        scene("home_running", setup_home_running, false),
        scene("home_failed", setup_home_failed, false),
        scene("home_question", setup_home_question, false),
        // A routine run at its step limit asks whether to keep going.
        scene("home_paused_run", setup_home_paused_run, false),
        scene("home_paused_found", setup_home_paused_found, false),
        // Needs you: everything waiting, from every chat, in one sheet.
        scene("home_needs_you", setup_home_needs_you, false),
        // Pick several: tick the choices, then Send.
        scene("home_question_multi", setup_home_question_multi, false),
        // A question with nothing to pick (a connector asking for a name) is answered in chat.
        scene("home_question_reply", setup_home_question_reply, false),
        scene("home_computer", setup_home_computer, false),
        scene("home_bot", setup_home_bot, false),
        click_scene("home_bot_personality", setup_home_bot, |w, _| {
            (w - 40.0, 547.0)
        }),
        click_scene("home_bot_edit_name", setup_home_bot, |w, _| {
            (w - 170.0, 133.0)
        }),
        scene("home_starting", setup_home_starting, false),
        // Right after connecting to a server: nothing of it has loaded yet.
        scene("home_connecting_fresh", setup_home_connecting_fresh, false),
        scene("home_loading", setup_home_loading, false),
        scene("home_server_error", setup_home_server_error, false),
        scene("home_api_error", setup_home_api_error, false),
        // Chat can't start: the server's own error, as the card shows it.
        scene("home_provider_error", setup_home_provider_error, false),
        scene("home_needs_provider", setup_home_needs_provider, false),
        scene("server_connect", setup_server_connect, true),
        #[cfg(target_os = "macos")]
        scene(
            "server_connect_local_stopped",
            |state| {
                setup_server_connect(state);
                state.saved_servers.active_profile_id = Some("local".into());
                state.local_data_folder = Some("/Users/demo/.rushdino".into());
                state.last_error =
                    Some("error sending request for url (http://127.0.0.1:28848/healthz)".into());
            },
            true,
        ),
        click_scene(
            "server_connect_local_ready",
            |state| {
                setup_server_connect(state);
                #[cfg(target_os = "macos")]
                {
                    state.local_discovered = Some("http://127.0.0.1:4100".into());
                }
            },
            |w, _| (w / 2.0 - 120.0, 290.0),
        ),
        scene("server_connect_first_run", setup_first_connect, true),
        steps_scene(
            "server_connect_first_run_escape",
            setup_first_connect,
            None,
            &[],
            Some("escape"),
        ),
        #[cfg(target_os = "macos")]
        click_scene(
            "server_connect_open_settings",
            setup_first_connect,
            |w, _| (w / 2.0 + 208.0, 564.0),
        ),
        scene(
            "server_connect_recovery",
            |state| {
                setup_server_connect(state);
                state.saved_servers.active_profile_id = Some("remote-1".into());
                state.server_status = ServerStatus::Error("Connection timed out".into());
                state.show_server_connect = true;
            },
            true,
        ),
        scene("server_connect_from_settings", setup_switch_server, false),
        // Connect on a saved server: the row connects while the server in use keeps running,
        // and a failure stays on the row.
        scene(
            "server_connect_connecting",
            |state| {
                setup_server_connect_switching(state);
                state.fixture_connect(Some("remote-1"), false, None);
            },
            false,
        ),
        scene(
            "server_connect_connect_failed",
            |state| {
                setup_server_connect_switching(state);
                state.fixture_connect(
                    None,
                    false,
                    Some((
                        "remote-1",
                        "error sending request for url (https://rushdino.example.com/healthz)",
                    )),
                );
            },
            false,
        ),
        scene(
            "server_connect_reconnecting",
            |state| {
                setup_server_connect(state);
                state.saved_servers.active_profile_id = Some("remote-1".into());
                state.active_server = Some(ActiveServerInfo {
                    profile_id: Some("remote-1".to_owned()),
                    name: "Railway Studio".to_owned(),
                    kind: ServerKind::Remote,
                    api_url: Some("https://rushdino.example.com".to_owned()),
                    from_env: false,
                });
                state.server_status = ServerStatus::Starting;
                state.show_server_connect = true;
                state.fixture_connect(None, true, None);
            },
            false,
        ),
        steps_scene(
            "server_connect_switch_escape",
            setup_switch_server,
            None,
            &[],
            Some("escape"),
        ),
        #[cfg(target_os = "macos")]
        click_scene(
            "server_connect_switch_cancel",
            setup_switch_server,
            |w, _| (w / 2.0 + 228.0, 564.0),
        ),
        scene(
            "server_connect_waiting",
            setup_server_connect_waiting,
            false,
        ),
        scene(
            "server_connect_code_refused",
            |state| {
                setup_server_connect(state);
                connect_snapshot::set_error(Some(
                    rushdino_desktop::client::pairing::CODE_REFUSED.to_owned(),
                ));
            },
            false,
        ),
        // Developer mode shows trace buttons and the trace browser.
        scene("home_dev", setup_home_dev, false),
        scene("home_dev_running", setup_home_dev_running, false),
        scene("home_dev_trace", setup_home_dev_trace, true),
        scene(
            "home_dev_trace_failures",
            setup_home_dev_trace_failures,
            false,
        ),
        scene("home_dev_trace_error", setup_home_dev_trace_error, false),
        // Sidebar search toggle (magnifier, left of "+").
        click_scene("home_search", setup_home, |_, _| (SIDEBAR_SEARCH, 23.0)),
        // A group draft opens over the current conversation. Return validates, Escape cancels.
        Scene {
            small: true,
            ..click_scene("groups_new", setup_home, NEW_GROUP)
        },
        scene("groups_chat", setup_groups, true),
        scene("groups_details", setup_groups_details, false),
        steps_scene(
            "groups_new_invalid",
            setup_home,
            Some(NEW_GROUP),
            &[],
            Some("enter"),
        ),
        steps_scene(
            "groups_new_escape",
            setup_home,
            Some(NEW_GROUP),
            &[],
            Some("escape"),
        ),
        // Choose the second bot and make it the lead without submitting a request.
        steps_scene(
            "groups_new_lead",
            setup_home,
            Some(NEW_GROUP),
            &[
                |w, h| (w / 2. - 192., h / 2. - 44.),
                |w, h| (w / 2. + 162., h / 2. - 44.),
            ],
            None,
        ),
        steps_scene(
            "groups_cancel_board",
            setup_board,
            Some(NEW_GROUP),
            &[|w, h| (w / 2. + 36., h / 2. + 215.)],
            None,
        ),
        // The Bots section's "+" button.
        click_scene("home_bot_editor", setup_home, NEW_BOT),
        // Create bot with no name: the Name field's red edge and the error under the form.
        steps_scene(
            "home_bot_editor_invalid",
            setup_home,
            Some(NEW_BOT),
            &[],
            Some("enter"),
        ),
        // Inspector close button (top right).
        click_scene("home_inspector_closed", setup_home, |w, _| (w - 36.0, 23.0)),
        // Inspector Work button opens that task's dialog on the Board.
        click_scene("home_work_board", setup_home, |w, _| (w - 40.0, 357.0)),
        // Inspector Setup "Model" select opens its popup menu.
        click_scene("home_setup_model", setup_home, SETUP_MODEL),
        // The picker with many providers: what bots use first, one of them out of quota, a long
        // catalog folded. Then a search over all of them, the arrow keys, and what did not load.
        click_scene("home_models", setup_home_models, SETUP_MODEL),
        Scene {
            text: Some("opus 5"),
            ..click_scene("home_models_search", setup_home_models, SETUP_MODEL)
        },
        Scene {
            text: Some("sonata"),
            ..click_scene("home_models_none", setup_home_models, SETUP_MODEL)
        },
        steps_scene(
            "home_models_all",
            setup_home_models,
            Some(SETUP_MODEL),
            &[],
            Some(
                "down down down down down down down down down down down down down down down down enter",
            ),
        ),
        click_scene("home_models_failed", setup_home_models_failed, SETUP_MODEL),
        // Board: view picker, columns, dialog, empty, loading and error; the small window
        // scrolls sideways.
        scene("board", setup_board, true),
        Scene {
            small: true,
            ..click_scene("board_list", setup_board, |w, _| (board_page_x(w, 1), 23.))
        },
        Scene {
            small: true,
            ..click_scene("board_archived", setup_board, |w, _| {
                (board_page_x(w, 2), 23.)
            })
        },
        click_scene("board_filters", setup_board, |w, _| {
            (board_start(w) + 252., 114.)
        }),
        click_scene("board_needs_you", setup_board, |w, _| {
            (board_start(w) + 222., 78.)
        }),
        click_scene("board_merge_offline", setup_board, |w, _| (w - 158., 277.)),
        click_scene("board_card_dialog", setup_board, |w, _| {
            (board_start(w) + 90., 209.)
        }),
        steps_scene(
            "board_list_dialog",
            setup_board,
            Some(|w, _| (board_page_x(w, 1), 23.)),
            &[|w, _| (board_start(w) + 166., 184.)],
            None,
        ),
        steps_scene(
            "board_archive_dialog",
            setup_board,
            Some(|w, _| (board_page_x(w, 2), 23.)),
            &[|w, _| (board_start(w) + 166., 136.)],
            None,
        ),
        scene("board_task", setup_board_task, true),
        click_scene("board_details_collapsed", setup_board_task, |w, _| {
            (w / 2. + 203., 214.)
        }),
        click_scene("board_request_reply", setup_board_task, |w, _| {
            (w / 2. + 105., 220.)
        }),
        // Signed out of GitHub: the task offers to sign in, under its pull requests.
        scene("board_pr_signed_out", setup_board_pr_signed_out, false),
        click_scene("board_pr_sign_in", setup_board_pr_signed_out, |w, _| {
            (w / 2. + 73., 478.)
        }),
        // A linked pull request: its review dialog from the task's Evidence.
        click_scene("board_pr_dialog", setup_board_pr, |w, _| {
            (w / 2. + 102., 430.)
        }),
        click_scene("board_pr_ready", setup_board_pr_ready, |w, _| {
            (w / 2. + 102., 430.)
        }),
        // Its parts open on demand: Checks, then Changes (the dialog recentres).
        steps_scene(
            "board_pr_parts",
            setup_board_pr,
            Some(|w, _| (w / 2. + 102., 430.)),
            &[|w, _| (w / 2. - 214., 483.), |w, _| (w / 2. - 214., 548.)],
            None,
        ),
        // Review… opens the review form.
        steps_scene(
            "board_pr_review",
            setup_board_pr_ready,
            Some(|w, _| (w / 2. + 102., 430.)),
            &[|w, _| (w / 2. + 105., 581.)],
            None,
        ),
        // Merge… asks how to merge in its own confirmation.
        steps_scene(
            "board_pr_merge",
            setup_board_pr_ready,
            Some(|w, _| (w / 2. + 102., 430.)),
            &[|w, _| (w / 2. + 215., 581.)],
            None,
        ),
        scene("board_done", setup_board_done, true),
        click_scene("board_delete_confirm", setup_board_done, |w, _| {
            (w / 2. + 431., 196.)
        }),
        scene(
            "board_peer_wait",
            |state| {
                setup_board_wait(state);
                let task = state
                    .bot_tasks
                    .iter_mut()
                    .find(|task| task.id == "k1")
                    .unwrap();
                task.status = "in_progress".into();
                task.wait.as_mut().unwrap().waiting_for = "reviewer".into();
                task.description.clear();
            },
            true,
        ),
        scene("board_wait_reason", setup_board_wait, true),
        scene(
            "board_deliverables",
            |state| {
                setup_board(state);
                let task = state
                    .bot_tasks
                    .iter_mut()
                    .find(|task| task.id == "k1")
                    .unwrap();
                task.title = "Compare rendered alternatives and hand off selected design".into();
                task.description.clear();
                task.expected_proof = Some("Two distinct rendered studies\nSelection rationale\nAccessible reference and final art assets with responsive intent".into());
                state.board_task_id = Some(task.id.clone());
            },
            true,
        ),
        scene("work_wait", setup_board_wait, true),
        scene("work_member", setup_member_queue, true),
        scene("board_empty", setup_board_empty, false),
        scene("board_loading", setup_board_loading, false),
        scene("board_error", setup_board_error, false),
        // The app sidebar hidden: the notch keeps Show sidebar, the page takes the width.
        scene("board_collapsed", setup_board_collapsed, true),
        scene("board_collapsed_task", setup_board_collapsed_task, false),
        // The app sidebar's Hide button hides it; ⌘\ hides it from the keyboard.
        click_scene("board_collapse_click", setup_board, |_, _| (214., 23.0)),
        steps_scene("board_collapse_key", setup_board, None, &[], Some("cmd-\\")),
        // Show sidebar in the notch brings it back.
        click_scene("board_expand_click", setup_board_collapsed, |_, _| {
            (106.0, 23.0)
        }),
        // The view picker's menu (All tasks, then each bot with its count).
        click_scene("board_view_menu", setup_board, |w, _| {
            (board_start(w) + 330., 114.)
        }),
        // A bot view: open the picker, choose the first bot (Dino).
        steps_scene(
            "board_view_bot",
            setup_board,
            Some(|w, _| (board_start(w) + 330., 114.)),
            &[|w, _| (board_start(w) + 330., 205.)],
            None,
        ),
        // Walk the open picker with the arrow keys and confirm the focused view.
        steps_scene(
            "board_keyboard_view",
            setup_board,
            Some(|w, _| (board_start(w) + 330., 114.)),
            &[],
            Some("down down enter"),
        ),
        // Many bots: the picker's menu lists them all.
        click_scene("board_many_bots", setup_board_many_bots, |w, _| {
            (board_start(w) + 330., 114.)
        }),
        // A click on the scrim closes the modal without opening the card under it.
        click_scene("board_task_scrim", setup_board_task, |_, _| (48.0, 160.0)),
        // Esc closes the dialog.
        steps_scene(
            "board_task_escape",
            setup_board_task,
            None,
            &[],
            Some("escape"),
        ),
        // A search that matches nothing: every column says so.
        steps_scene(
            "board_filter_none",
            setup_board,
            Some(|w, _| (board_start(w) + 90., 114.)),
            &[],
            Some("z z z"),
        ),
        // Esc in search clears it and leaves it.
        steps_scene(
            "board_search_escape",
            setup_board,
            Some(|w, _| (board_start(w) + 90., 114.)),
            &[],
            Some("z z z escape"),
        ),
        // Brain: Memory list, inspector (docked and floating), History with Undo, Skills,
        // Learning, loading and error. The tabs sit in the header row; the
        // Memory rows used below are a pin (152), Guidance (262), a bot's (409) and a
        // project's memory with inline code (502).
        scene("brain", setup_brain, true),
        Scene {
            small: true,
            ..click_scene("brain_inspector", setup_brain, |w, _| {
                (472.0 + shift(w), 152.0)
            })
        },
        Scene {
            small: true,
            ..click_scene("brain_record_inspector", setup_brain, |w, _| {
                (472.0 + shift(w), 502.0)
            })
        },
        click_scene("brain_guidance_inspector", setup_brain, |w, _| {
            (472.0 + shift(w), 262.0)
        }),
        click_scene("brain_bot_inspector", setup_brain, |w, _| {
            (472.0 + shift(w), 409.0)
        }),
        // Esc closes the inspector. Search hides until wanted: its button atop the sidebar or
        // "/" opens it; Esc clears it, then hides it.
        steps_scene(
            "brain_inspector_esc",
            setup_brain,
            Some(|w, _| (472.0 + shift(w), 502.0)),
            &[],
            Some("escape"),
        ),
        click_scene("brain_search_open", setup_brain, |w, _| (w - 38.0, 23.0)),
        steps_scene("brain_search", setup_brain, None, &[], Some("/ b u n")),
        steps_scene(
            "brain_search_cleared",
            setup_brain,
            None,
            &[],
            Some("/ b u n escape"),
        ),
        steps_scene(
            "brain_search_hidden",
            setup_brain,
            None,
            &[],
            Some("/ b u n escape escape"),
        ),
        // The app sidebar hidden: the notch keeps Show sidebar, the page takes the width.
        scene("brain_collapsed", setup_brain_collapsed, true),
        click_scene("brain_collapse_click", setup_brain, |_, _| {
            (HIDE_SIDEBAR, 23.0)
        }),
        steps_scene("brain_collapse_key", setup_brain, None, &[], Some("cmd-\\")),
        click_scene("brain_expand_click", setup_brain_collapsed, |_, _| {
            (106.0, 23.0)
        }),
        steps_scene(
            "brain_collapsed_inspector",
            setup_brain_collapsed,
            Some(|w, _| (300.0 + shift(w), 502.0)),
            &[],
            None,
        ),
        // Every tab with the app sidebar hidden.
        steps_scene(
            "brain_collapsed_skills",
            setup_brain,
            Some(|w, _| (tab_x(w, 1), 23.0)),
            &[],
            Some("cmd-\\"),
        ),
        steps_scene(
            "brain_collapsed_learning",
            setup_brain_learning,
            Some(|w, _| (tab_x(w, 2), 23.0)),
            &[|w, _| (sub_x(w, 1), 66.0)],
            Some("cmd-\\"),
        ),
        steps_scene(
            "brain_collapsed_history",
            setup_brain,
            Some(|w, _| (w - 56.0, 66.0)),
            &[],
            Some("cmd-\\"),
        ),
        // A long code span in the quote wraps inside the inspector, docked and floating.
        Scene {
            small: true,
            ..click_scene("brain_long_code_inspector", setup_brain, |w, _| {
                (472.0 + shift(w), 610.0)
            })
        },
        // A staged Guidance item: its row's marker, then its inspector's title.
        scene("brain_staged", setup_brain_learning, false),
        click_scene("brain_staged_inspector", setup_brain_learning, |w, _| {
            (472.0 + shift(w), 152.0)
        }),
        click_scene("brain_history", setup_brain, |w, _| (w - 56.0, 66.0)),
        click_scene(
            "brain_history_undo_failed",
            setup_brain_undo_failed,
            |w, _| (w - 56.0, 66.0),
        ),
        click_scene("brain_skills", setup_brain, |w, _| (tab_x(w, 1), 23.0)),
        steps_scene(
            "brain_skill_inspector",
            setup_brain,
            Some(|w, _| (tab_x(w, 1), 23.0)),
            &[|w, _| (536.0 + shift(w), 152.0)],
            None,
        ),
        steps_scene(
            "brain_undo_menu",
            setup_brain,
            Some(|w, _| (w - 56.0, 66.0)),
            &[|w, _| (w - 56.0, 196.0)],
            None,
        ),
        scene("brain_loading", setup_brain_loading, false),
        scene("brain_empty", setup_brain_empty, false),
        scene("brain_error", setup_brain_error, false),
        steps_scene(
            "brain_keyboard_tab",
            setup_brain,
            None,
            &[],
            Some("tab tab tab tab"),
        ),
        steps_scene(
            "brain_keyboard_row",
            setup_brain,
            None,
            &[],
            Some("tab tab tab tab tab tab tab down"),
        ),
        steps_scene(
            "brain_skill_proposals",
            setup_brain_skill_proposals,
            Some(|w, _| (tab_x(w, 1), 23.0)),
            &[|w, _| (536.0 + shift(w), 152.0)],
            None,
        ),
        steps_scene(
            "brain_learning_health",
            setup_brain_learning,
            Some(|w, _| (tab_x(w, 2), 23.0)),
            &[|w, _| (536.0 + shift(w), 286.0)],
            None,
        ),
        steps_scene(
            "brain_learning_agenda",
            setup_brain_learning,
            Some(|w, _| (tab_x(w, 2), 23.0)),
            &[|w, _| (sub_x(w, 1), 66.0), |_, _| (536.0, 134.0)],
            None,
        ),
        // Add gap opens the queue form on the page surface, not inside a card.
        steps_scene(
            "brain_learning_add_gap",
            setup_brain_learning,
            Some(|_, _| (140.0, 125.0)),
            &[
                |_, _| (458.0, 23.0),
                |_, _| (536.0, 134.0),
                |_, _| (854.0, 22.0),
            ],
            None,
        ),
        steps_scene(
            "brain_learning_research",
            setup_brain_learning,
            Some(|w, _| (tab_x(w, 2), 23.0)),
            &[|w, _| (sub_x(w, 2), 66.0), |_, _| (536.0, 164.0)],
            None,
        ),
        // My Space shows the files and the bots working on them.
        Scene {
            small: true,
            ..click_scene("spaces", setup_spaces, |w, _| {
                (side_width(w) + 180.0, 118.0)
            })
        },
        scene("spaces_overview", setup_spaces, true),
        scene("spaces_my_space", setup_spaces, false),
        steps_scene(
            "spaces_find_folder",
            setup_spaces,
            Some(SPACES_OVERVIEW_SEARCH),
            &[],
            Some("m u s i c"),
        ),
        Scene {
            small: true,
            ..steps_scene(
                "spaces_find_file",
                setup_spaces,
                Some(SPACES_OVERVIEW_SEARCH),
                &[],
                Some("s o n g"),
            )
        },
        Scene {
            small: true,
            ..click_scene("spaces_subfolder", setup_spaces, |w, _| {
                (426.0 + shift(w), 108.0)
            })
        },
        steps_scene(
            "spaces_parent_folder",
            setup_spaces,
            Some(|w, _| (426.0 + shift(w), 108.0)),
            &[SPACES_CRUMB_HOME],
            None,
        ),
        steps_scene(
            "spaces_subfolder_new",
            setup_spaces,
            Some(|w, _| (426.0 + shift(w), 108.0)),
            &[|w, _| (w - 356.0, 68.0)],
            None,
        ),
        scene("spaces_empty_folder", setup_spaces_empty_folder, false),
        scene("spaces_empty", setup_spaces_empty, false),
        scene("spaces_loading", setup_spaces_loading, false),
        scene("spaces_folder_loading", setup_spaces_folder_loading, false),
        Scene {
            small: true,
            ..click_scene("spaces_home_new", setup_spaces, |w, _| (w - 356.0, 68.0))
        },
        steps_scene(
            "spaces_home_folder",
            setup_spaces,
            Some(|w, _| (w - 356.0, 68.0)),
            &[|w, _| (w - 330.0, 123.0)],
            Some("r e s e a r c h"),
        ),
        click_scene("spaces_empty_new", setup_spaces_empty_folder, |w, _| {
            (w - 52.0, 68.0)
        }),
        scene("spaces_missing_folder", setup_spaces_missing_folder, true),
        // The Library search lists the open Space's matching files and folders.
        steps_scene(
            "spaces_library_search",
            setup_spaces,
            Some(|w, _| (w - 170.0, 23.0)),
            &[],
            Some("r e"),
        ),
        // "+ New" opens the menu of folder, canvas, song, doc and adding files.
        click_scene("spaces_new_menu", setup_spaces, |w, _| (w - 356.0, 68.0)),
        scene("spaces_all_folders", setup_spaces, false),
        steps_scene(
            "spaces_filtered",
            setup_spaces,
            Some(|w, _| (w - 434.0, 68.0)),
            &[|w, _| (w - 434.0, 152.0)],
            None,
        ),
        // Bot Info dialogs: Telegram (Connect) and routines (Create a routine).
        click_scene(
            "telegram_dialog_connect",
            setup_telegram_disconnected,
            TELEGRAM_CONNECT,
        ),
        // Not at the small size: there the inspector's Connect row sits below the fold.
        click_scene(
            "telegram_dialog_enable",
            setup_telegram_disabled,
            TELEGRAM_CONNECT,
        ),
        click_scene(
            "telegram_dialog_pairing",
            setup_telegram_pairing,
            TELEGRAM_CONNECT,
        ),
        Scene {
            final_hover: Some(|w, h| (w / 2.0 + 139.0, h / 2.0 + 7.0)),
            ..click_scene(
                "telegram_dialog_pairing_tooltip_renew",
                setup_telegram_pairing,
                TELEGRAM_CONNECT,
            )
        },
        click_scene(
            "telegram_dialog_connected",
            setup_telegram_connected,
            TELEGRAM_CONNECT,
        ),
        Scene {
            final_hover: Some(TELEGRAM_REPLACE),
            ..click_scene(
                "telegram_dialog_connected_tooltip_replace",
                setup_telegram_connected,
                TELEGRAM_CONNECT,
            )
        },
        // A request in flight: Escape must not close the dialog.
        steps_scene(
            "telegram_dialog_busy_escape",
            setup_telegram_busy,
            Some(TELEGRAM_CONNECT),
            &[],
            Some("escape"),
        ),
        click_scene(
            "telegram_dialog_load_error",
            setup_telegram_load_error,
            TELEGRAM_CONNECT,
        ),
        steps_scene(
            "telegram_dialog_disconnect_confirm",
            setup_telegram_connected,
            Some(TELEGRAM_CONNECT),
            &[TELEGRAM_DISCONNECT],
            None,
        ),
        steps_scene(
            "telegram_dialog_disconnect_cancel",
            setup_telegram_connected,
            Some(TELEGRAM_CONNECT),
            &[TELEGRAM_DISCONNECT, TELEGRAM_DISCONNECT_CANCEL],
            None,
        ),
        steps_scene(
            "telegram_dialog_replace",
            setup_telegram_connected,
            Some(TELEGRAM_CONNECT),
            &[TELEGRAM_REPLACE],
            None,
        ),
        steps_scene(
            "telegram_dialog_replace_cancel",
            setup_telegram_connected,
            Some(TELEGRAM_CONNECT),
            &[TELEGRAM_REPLACE, TELEGRAM_CANCEL],
            None,
        ),
        click_scene(
            "telegram_dialog_pairing_expired",
            setup_telegram_pairing_expired,
            TELEGRAM_CONNECT,
        ),
        steps_scene(
            "telegram_dialog_overview_enter",
            setup_telegram_connected,
            Some(TELEGRAM_CONNECT),
            &[],
            Some("enter"),
        ),
        // Enter right after opening, empty field: validates in place, dialog stays open.
        steps_scene(
            "telegram_dialog_enter_empty",
            setup_telegram_disconnected,
            Some(TELEGRAM_CONNECT),
            &[],
            Some("enter"),
        ),
        steps_scene(
            "telegram_dialog_escape",
            setup_telegram_pairing,
            Some(TELEGRAM_CONNECT),
            &[],
            Some("escape"),
        ),
        click_scene("routines_dialog_list", setup_routines_list, CREATE_ROUTINE),
        click_scene("routines_dialog_form", setup_routines_form, CREATE_ROUTINE),
        // A save stopped on an empty name: the Name field's edge turns red.
        click_scene(
            "routines_dialog_form_invalid",
            setup_routines_form_invalid,
            CREATE_ROUTINE,
        ),
        click_scene(
            "routines_dialog_empty",
            setup_routines_empty,
            CREATE_ROUTINE,
        ),
        click_scene("routines_dialog_edit", setup_routines_edit, CREATE_ROUTINE),
        click_scene(
            "routines_dialog_edit_custom",
            setup_routines_edit_custom,
            CREATE_ROUTINE,
        ),
        Scene {
            small: true,
            ..click_scene(
                "routines_dialog_form_small",
                setup_routines_form,
                CREATE_ROUTINE,
            )
        },
        // Channels: the chosen chat's review beside its bots, people and notes; the small
        // window stacks the panel under the chat.
        scene("channels_active", setup_channels_active, true),
        scene("channels_pending_group", setup_channels, true),
        scene(
            "channels_empty_sections",
            setup_channels_empty_sections,
            false,
        ),
        scene(
            "channels_section_errors",
            setup_channels_section_errors,
            false,
        ),
        scene(
            "channels_detail_loading",
            setup_channels_detail_loading,
            false,
        ),
        scene("channels_empty", setup_channels_empty, false),
        scene("channels_loading", setup_channels_loading, false),
        scene("channels_error", setup_channels_error, false),
        click_scene("channels_state_menu", setup_channels, CHANNEL_STATE_MENU),
        steps_scene(
            "channels_confirm_block",
            setup_channels,
            Some(CHANNEL_STATE_MENU),
            &[CHANNEL_STATE_BLOCKED],
            None,
        ),
        steps_scene(
            "channels_confirm_block_escape",
            setup_channels,
            Some(CHANNEL_STATE_MENU),
            &[CHANNEL_STATE_BLOCKED],
            Some("escape"),
        ),
        steps_scene(
            "channels_keyboard_down",
            setup_channels,
            Some(CHANNEL_FIRST_ROW),
            &[],
            Some("down"),
        ),
        // A task started from the chat opens its dialog on the Board.
        click_scene(
            "channels_task_opens_board",
            setup_channels_active,
            CHANNEL_FIRST_TASK,
        ),
        // Settings.
        scene("settings_server", setup_settings_server, true),
        scene("settings_app", setup_settings_app, true),
        scene("settings_hosted_server", setup_hosted_server, true),
        scene("settings_hosted_providers", setup_hosted_providers, true),
        // Settings › Server › ⋯ › Export chats…: choosing, one bot, writing, saved, none.
        scene("settings_export_chats", setup_export_chats, false),
        scene("settings_export_chats_bot", setup_export_chats_bot, false),
        scene(
            "settings_export_chats_saving",
            setup_export_chats_saving,
            false,
        ),
        scene(
            "settings_export_chats_saved",
            setup_export_chats_saved,
            false,
        ),
        scene("settings_export_chats_none", setup_export_chats_none, false),
        scene("settings_move_data", setup_settings_move_data, false),
        scene(
            "settings_move_data_merge",
            setup_settings_move_data_merge,
            false,
        ),
        scene(
            "settings_move_data_merge_done",
            setup_settings_move_data_merge_done,
            false,
        ),
        scene(
            "settings_move_data_running",
            setup_settings_move_data_running,
            false,
        ),
        click_scene(
            "settings_move_data_background",
            setup_settings_move_data_running,
            // Dialogs sit in the middle of the window.
            |w, _| (w / 2.0 + 195.0, 542.0),
        ),
        scene(
            "settings_move_data_summary",
            setup_settings_move_data_summary,
            true,
        ),
        click_scene(
            "settings_move_data_details",
            setup_settings_move_data_summary,
            |w, _| (w / 2.0 - 212.0, 456.0),
        ),
        scene("settings_move_data_notice", setup_move_notice, false),
        click_scene(
            "settings_move_data_notice_open",
            setup_move_notice,
            |_, _| (1140.0, 99.0),
        ),
        scene(
            "settings_move_data_notice_failed",
            setup_move_notice_failed,
            false,
        ),
        scene(
            "settings_move_data_done",
            setup_settings_move_data_done,
            false,
        ),
        scene(
            "settings_move_data_failed",
            setup_settings_move_data_failed,
            false,
        ),
        scene("settings_server_moved", setup_settings_server_moved, false),
        // A staged server update waits behind Install update; rare actions sit in ⋯ menus.
        scene(
            "settings_server_update_ready",
            setup_settings_server_update_ready,
            true,
        ),
        scene(
            "settings_server_hosted_update",
            setup_settings_server_hosted_update,
            false,
        ),
        // A newer release on a server that can't install it itself: the one action its
        // placement allows, and the hint for what the button leaves to do.
        scene(
            "settings_server_update_railway",
            setup_settings_server_update_railway,
            false,
        ),
        scene(
            "settings_server_update_railway_done",
            setup_settings_server_update_railway_done,
            false,
        ),
        scene(
            "settings_server_update_hosted_deploy",
            setup_settings_server_update_hosted_deploy,
            false,
        ),
        scene(
            "settings_server_update_by_hand",
            setup_settings_server_update_by_hand,
            false,
        ),
        scene(
            "settings_server_update_source",
            setup_settings_server_update_source,
            false,
        ),
        scene(
            "settings_server_update_app_bound",
            setup_settings_server_update_app_bound,
            false,
        ),
        click_scene(
            "settings_server_server_menu",
            setup_settings_server_update_ready,
            SERVER_ROW_MORE,
        ),
        click_scene(
            "settings_server_updates_menu",
            setup_settings_server_update_ready,
            SERVER_VERSION_MORE,
        ),
        scene(
            "settings_server_cant_connect",
            setup_settings_server_cant_connect,
            false,
        ),
        scene("settings_providers", setup_settings_providers, true),
        scene(
            "settings_providers_accounts",
            setup_settings_providers_accounts,
            true,
        ),
        scene(
            "settings_providers_add_account",
            setup_settings_add_account,
            true,
        ),
        // Services that take a key: web search saved, the rest offered under Add.
        scene(
            "settings_providers_services",
            setup_settings_providers_services,
            true,
        ),
        scene(
            "settings_providers_add_service",
            setup_settings_providers_add_service,
            false,
        ),
        // A row opens to every quota window of its plan.
        scene(
            "settings_providers_expanded",
            setup_settings_providers_expanded,
            false,
        ),
        // OpenRouter's + opens sign-in and the key's field under Add.
        scene(
            "settings_providers_add_openrouter",
            setup_settings_providers_add_openrouter,
            false,
        ),
        // A saved model key is an account; Replace key opens its field under the list.
        scene(
            "settings_providers_keys",
            setup_settings_providers_keys,
            false,
        ),
        scene(
            "settings_hosted_providers_signed_in",
            setup_hosted_providers_signed_in,
            false,
        ),
        // On this computer with no subscription yet: the CLIs found here, and ChatGPT and
        // Claude to sign in to under Add.
        scene(
            "settings_providers_local_sign_in",
            setup_settings_providers_local_sign_in,
            false,
        ),
        // ChatGPT's sign-in waiting; the server on this computer catches the redirect.
        scene(
            "settings_providers_signing_in",
            setup_settings_providers_signing_in,
            false,
        ),
        // Claude's sign-in waiting for the code its page shows, pasted back in its row.
        scene(
            "settings_providers_claude_paste",
            setup_settings_providers_claude_paste,
            false,
        ),
        // Before the CLI check answers, and when it fails.
        scene(
            "settings_providers_loading",
            setup_settings_providers_loading,
            false,
        ),
        scene(
            "settings_providers_error",
            setup_settings_providers_error,
            false,
        ),
        // Every supported CLI shows: two not installed yet, with Install and the command.
        scene(
            "settings_providers_not_installed",
            setup_settings_providers_not_installed,
            false,
        ),
        // Install… asks first; Sign in… shows the command to run.
        scene(
            "settings_providers_install_confirm",
            setup_settings_providers_install_confirm,
            false,
        ),
        scene(
            "settings_providers_cli_sign_in",
            setup_settings_providers_cli_sign_in,
            false,
        ),
        // Codex and Claude Code sign in from the app: before it starts, Codex's code to type,
        // and the field for Claude Code's code.
        scene(
            "settings_providers_cli_app_sign_in",
            setup_settings_providers_cli_app_sign_in,
            false,
        ),
        scene(
            "settings_providers_cli_device_code",
            setup_settings_providers_cli_device_code,
            false,
        ),
        scene(
            "settings_providers_cli_paste_code",
            setup_settings_providers_cli_paste_code,
            false,
        ),
        scene(
            "settings_providers_installing",
            setup_settings_providers_installing,
            false,
        ),
        scene(
            "settings_providers_installing_found",
            setup_settings_providers_installing_found,
            false,
        ),
        scene(
            "settings_providers_install_failed",
            setup_settings_providers_install_failed,
            false,
        ),
        scene(
            "settings_server_devmode",
            setup_settings_server_devmode,
            true,
        ),
        scene(
            "settings_server_devmode_end",
            setup_settings_server_devmode_end,
            true,
        ),
        scene("settings_connectors", setup_settings_connectors, true),
        scene(
            "settings_connectors_remove_gmail",
            setup_settings_connectors_remove_gmail,
            true,
        ),
        steps_scene(
            "settings_connectors_menu",
            setup_settings_connectors,
            Some(CONNECTORS_GMAIL_MORE),
            &[],
            None,
        ),
        scene(
            "settings_connectors_empty",
            setup_settings_connectors_empty,
            false,
        ),
        scene(
            "settings_connectors_many",
            setup_settings_connectors_many,
            true,
        ),
        scene(
            "settings_connectors_add_gmail",
            setup_settings_connectors_add_gmail,
            false,
        ),
        scene(
            "settings_connectors_add_github",
            setup_settings_connectors_add_github,
            false,
        ),
        // GitHub added on a machine not signed in to GitHub: its row asks to sign in.
        scene(
            "settings_connectors_github_signed_out",
            setup_settings_connectors_github_signed_out,
            false,
        ),
        // Its Sign in: the one-time code to enter on GitHub, no app to register.
        click_scene(
            "settings_connectors_github_sign_in",
            setup_settings_connectors_github_signed_out,
            |w, _| (w - 215., 183.),
        ),
        scene(
            "settings_connectors_add_supabase",
            setup_settings_connectors_add_supabase,
            false,
        ),
        scene(
            "settings_connectors_error",
            setup_settings_connectors_error,
            false,
        ),
        scene(
            "settings_connectors_loading",
            setup_settings_connectors_loading,
            false,
        ),
        scene(
            "settings_mcp_servers_loading",
            setup_settings_mcp_servers_loading,
            false,
        ),
        scene("settings_mcp_servers", setup_settings_mcp_servers, true),
        scene("settings_sandbox", setup_settings_sandbox, true),
        scene(
            "settings_sandbox_confirm",
            setup_settings_sandbox_confirm,
            false,
        ),
        scene(
            "settings_sandbox_empty",
            setup_settings_sandbox_empty,
            false,
        ),
        // Switch from Apps using the same list. There are no custom servers yet.
        click_scene(
            "settings_mcp_servers_empty",
            setup_settings_connectors_empty,
            |w, _| (page_x0(w) + (w - page_x0(w) + 640.0) / 2.0 - 52.0, 68.0),
        ),
        scene(
            "settings_mcp_servers_many",
            setup_settings_mcp_servers_many,
            false,
        ),
        scene(
            "settings_mcp_servers_add",
            setup_settings_mcp_servers_add,
            false,
        ),
        scene(
            "settings_mcp_servers_add_key",
            setup_settings_mcp_servers_add_key,
            false,
        ),
        scene(
            "settings_mcp_servers_edit",
            setup_settings_mcp_servers_edit,
            false,
        ),
        scene(
            "settings_mcp_servers_remove",
            setup_settings_mcp_servers_remove,
            false,
        ),
        scene("settings_server_computers", setup_settings_computers, true),
        scene(
            "settings_server_computers_code",
            setup_settings_computers_code,
            false,
        ),
        scene("settings_usage", setup_metrics, true),
        scene("settings_usage_dreaming", setup_usage_dreaming, true),
        scene("settings_usage_tasks", setup_usage_tasks, true),
        click_scene("settings_usage_tasks_trace", setup_usage_tasks, |_, _| {
            (1024.0, 304.0)
        }),
        scene("settings_usage_sparse", setup_metrics_sparse, false),
        scene("settings_usage_empty", setup_metrics_empty, false),
        scene(
            "settings_usage_loading",
            |state| setup_metrics_with(state, json!({ "loading": true })),
            false,
        ),
        scene("settings_usage_error", setup_metrics_error, false),
        scene(
            "settings_usage_refresh_error",
            setup_metrics_refresh_error,
            false,
        ),
        click_scene("settings_usage_click_30d", setup_metrics, METRICS_RANGE_30D),
        steps_scene(
            "settings_usage_keyboard_24h",
            setup_metrics,
            Some(METRICS_RANGE_30D),
            &[],
            Some("left left"),
        ),
        scene("settings_usage_tools", setup_metrics_tools, true),
        scene(
            "settings_usage_tools_filtered_error",
            setup_metrics_tools_error,
            false,
        ),
        scene("settings_usage_cache", setup_metrics_cache, true),
        scene("settings_usage_breakdown", setup_metrics_breakdown, true),
        scene(
            "settings_usage_breakdown_empty",
            setup_metrics_breakdown_empty,
            false,
        ),
        scene("settings_usage_compare", setup_metrics_compare, true),
        scene(
            "settings_usage_compare_prompt",
            setup_metrics_compare_prompt,
            false,
        ),
        scene(
            "settings_usage_bottlenecks",
            setup_metrics_bottlenecks,
            true,
        ),
        steps_scene(
            "settings_usage_tabs_keyboard",
            setup_metrics_bottlenecks,
            Some(|w, _| (755.0 + shift(w) / 2.0, 126.0)),
            &[],
            Some("left"),
        ),
        Scene {
            final_hover: Some(|w, _| (951.0 + shift(w) / 2.0, 203.0)),
            ..scene(
                "settings_usage_bottlenecks_trace_tooltip",
                setup_metrics_bottlenecks,
                false,
            )
        },
        click_scene(
            "settings_usage_bottlenecks_trace",
            setup_metrics_bottlenecks,
            |w, _| (951.0 + shift(w) / 2.0, 203.0),
        ),
        scene(
            "settings_usage_bottlenecks_empty",
            |state| {
                metrics_tab(state, "Bottlenecks", json!({ "bottlenecks": {} }));
            },
            false,
        ),
        scene(
            "settings_usage_bottlenecks_error",
            setup_metrics_bottlenecks_error,
            false,
        ),
        scene(
            "settings_usage_devmode_off",
            setup_metrics_devmode_off,
            true,
        ),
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
        markdown_editor::init(app);
        theme::init_theme(app);
        // The window as current macOS draws it: on glass (`glass` paints what stands in for it).
        vibrancy::pretend(Backdrop::Glass, app);
        // Paint where the macOS traffic lights sit, so a header under them shows, and draw the
        // macOS window on every OS (a Linux capture would add its own title bar).
        rushdino_desktop::shell::use_macos_chrome();
        app.set_global(rushdino_desktop::shell::TrafficLightsGuide(
            [0xff5f57, 0xfebc2e, 0x28c840].map(theme::hex),
        ));
        // The app's shortcuts (⌘\ toggles the app sidebar), as the menu bar binds them.
        app.bind_keys(rushdino_desktop::app_menu::key_bindings());
        // Settings › App offers the menu bar icon as it does on macOS.
        app.set_global(rushdino_desktop::menu_bar::MenuBarPrefs::default());
        app.new(|_| {
            let mut state = AppState::new_idle();
            apply_base_fixture(&mut state);
            state
        })
    });

    let mut saved = Vec::new();
    let mut ineffective_clicks = Vec::new();
    for (mode, pref) in [
        ("light", AppearancePreference::Light),
        ("dark", AppearancePreference::Dark),
    ] {
        if std::env::args()
            .nth(2)
            .is_none_or(|filter| "gallery".starts_with(&filter))
        {
            saved.extend(capture_gallery(&mut cx, pref, mode, &out_dir));
        }
        for scene in scenes() {
            // Optional second argument: capture only scenes whose name starts with it.
            if let Some(only) = std::env::args().nth(2)
                && !scene.name.starts_with(&only)
            {
                continue;
            }
            let mut sizes = vec![(LARGE, "")];
            if scene.small {
                sizes.push((SMALL, "_small"));
            }
            if scene.name == "board_task" {
                sizes.push(((780., 680.), "_narrow"));
            }
            if ON_OPAQUE.contains(&scene.name) {
                sizes.push((LARGE, OPAQUE));
            }
            for (dims, suffix) in sizes {
                let file = format!("{}_{mode}{suffix}.png", scene.name);
                let backdrop = if suffix == OPAQUE {
                    Backdrop::Opaque
                } else {
                    Backdrop::Glass
                };
                cx.update(|app| vibrancy::pretend(backdrop, app));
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
        for (scene, path, kind) in [
            ("file_document_markdown", "Launch.md", "doc"),
            ("file_document_cursors", "Launch.md", "doc"),
            ("file_document_plain_text", "notes.txt", "text"),
            ("file_document_revision", "Launch.md", "doc"),
            ("file_page_history", "Revenue.html", "text"),
            ("file_page_earlier", "Revenue.html", "text"),
            ("file_video_empty", "Launch.rdvideo", "video"),
            ("file_video_error", "Launch.rdvideo", "video"),
        ] {
            if std::env::args().nth(2).is_some_and(|prefix| {
                let key = match prefix.as_str() {
                    "file_text" => "file_document_plain_text",
                    "file_revision" => "file_document_revision",
                    key => key,
                };
                !scene.starts_with(key)
            }) {
                continue;
            }
            let body = if path.ends_with(".html") {
                REVENUE_PAGE
            } else {
                LAUNCH_NOTES
            };
            cx.update(|app| {
                app_state.update(app, |s, cx| {
                    apply_base_fixture(s);
                    s.api = None;
                    s.set_appearance(pref, None, cx);
                })
            });
            let detail = json!({
                "file": {"id":"preview", "spaceId":"studio", "path":path, "kind":kind, "conversationId":"studio-chat"}
            });
            let handle: AnyWindowHandle = if scene == "file_document_revision" {
                cx.open_offscreen_window(size(px(1240.), px(820.)), |window, app| {
                    rushdino_desktop::views::file_page::document::readonly::preview(
                        body, window, app,
                    )
                })
                .expect("open file preview")
                .into()
            } else {
                let contents = if kind == "video" {
                    FileContents::Video {
                        failed: scene == "file_video_error",
                    }
                } else {
                    FileContents::Document(body.to_owned())
                };
                let detail = serde_json::from_value(detail).expect("file detail");
                let (window, page) = file_page::open(
                    &mut cx,
                    &app_state,
                    ("studio", path),
                    (1240.0, 820.0),
                    Some(detail),
                    contents,
                );
                if scene == "file_document_cursors" {
                    let ticked = Change {
                        verb: ChangeVerb::Editing,
                        what: Some("“Review checklist”".into()),
                        about: "Review checklist".into(),
                        spots: vec!["block-3".into()],
                    };
                    let bots = [("architect", "review checklist"), ("main", "schedule")];
                    let cursors = file_page::at_work(path, &bots, vec![ticked]);
                    cx.update(|app| page_snapshot::cursors(&page, cursors, app));
                }
                if scene.starts_with("file_page_") {
                    let earlier = (scene == "file_page_earlier").then(|| body.to_owned());
                    let menu = earlier.is_none();
                    let versions = page_versions();
                    cx.update(|app| page_snapshot::versions(&page, versions, earlier, app));
                    settle(&mut cx);
                    if menu {
                        // The control before the page's own group; on macOS another one follows
                        // it there, since only macOS runs pages and so offers their source.
                        let x = if cfg!(target_os = "macos") {
                            1071.
                        } else {
                            1101.
                        };
                        click(&mut cx, window, x, 26.);
                    }
                }
                window
            };
            settle(&mut cx);
            let file = format!("{scene}_{mode}.png");
            cx.capture_screenshot(handle)
                .unwrap()
                .save(out_dir.join(&file))
                .unwrap();
            saved.push(file);
            file_page::close(&mut cx, &app_state, handle);
        }
        let only = std::env::args().nth(2);
        saved.extend(canvas::capture(
            &mut cx,
            &app_state,
            pref,
            mode,
            &out_dir,
            only.as_deref(),
        ));
        if only
            .as_deref()
            .is_none_or(|only| song::SCENE.starts_with(only))
        {
            saved.extend(song::capture(&mut cx, &app_state, pref, mode, &out_dir));
        }
        if only
            .as_deref()
            .is_none_or(|only| only.starts_with(menu_bar::SCENE))
        {
            saved.extend(menu_bar::capture(&mut cx, &app_state, pref, mode, &out_dir));
        }
        if only
            .as_deref()
            .is_none_or(|only| team::SCENE.starts_with(only))
        {
            saved.extend(team::capture(&mut cx, &app_state, pref, mode, &out_dir));
        }
        saved.extend(media::capture(
            &mut cx,
            &app_state,
            pref,
            mode,
            &out_dir,
            only.as_deref(),
        ));
    }

    // Keep the comparison page portable: each link is relative to this capture directory.
    if !saved.is_empty() {
        let index = include_str!("gallery/index.html").replace(
            "/* CAPTURES */ []",
            &serde_json::to_string(&saved).expect("serialize gallery filenames"),
        );
        std::fs::write(out_dir.join("gallery.html"), index).expect("write gallery index");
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
        // Capture the settled dialog, including its close and delete buttons.
        app.set_reduce_motion(
            scene.final_hover.is_some()
                || scene.name.starts_with("board")
                || scene.name == "work_wait",
        );
        app_state.update(app, |s, cx| {
            apply_base_fixture(s);
            (scene.setup)(s);
            // Fixtures arrive as if the server had answered; loading scenes clear the flags.
            if s.messages_loaded {
                s.direct_messages_loaded_for = s.active_bot_id.clone();
            }
            // The Groups button is in the sidebar, which starts hidden on narrow windows.
            if scene.name.starts_with("groups_") && side_width(width) == 0.0 {
                s.sidebar.set_window_width(px(width));
                s.sidebar.toggle(None);
            }
            s.set_appearance(pref, None, cx);
            cx.notify();
        });
    });

    let window: AnyWindowHandle = cx
        .open_offscreen_window(size(px(width), px(height)), |window, app| {
            let shell = app.new(|cx| RootShell::new(app_state.clone(), window, cx));
            let shown: AnyView = if vibrancy::current(app) == Backdrop::Glass {
                app.new(|_| glass::OnGlass(shell.into())).into()
            } else {
                shell.into()
            };
            app.new(|cx| Root::new(shown, window, cx))
        })
        .expect("open offscreen RushDino window")
        .into();

    // Deliver the first post-layout frame, as the platform would for a visible window.
    cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
        .expect("settle initial layout");
    settle(cx);
    if let Some(id) = dev_snapshot::initial_trace() {
        cx.update_window(window, |_, window, app| {
            rushdino_desktop::views::chat::dev::open_trace(app_state.clone(), id, window, app);
        })
        .expect("open trace browser");
        settle(cx);
    }
    if scene.name.starts_with("settings_move_data_notice") {
        cx.advance_clock(std::time::Duration::from_millis(550));
        cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
            .expect("finish notification entrance");
        settle(cx);
    }
    let mut effective = true;
    if let Some(click) = scene.click {
        if let Some(hover) = scene.hover {
            cx.simulate_mouse_move(
                window,
                window_point(hover, width, height),
                None,
                Modifiers::default(),
            );
            settle(cx);
        }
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
    if let Some(text) = scene.text {
        cx.simulate_input(window, text);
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

    if scene.name == "avatar_hover" {
        cx.simulate_mouse_move(
            window,
            point(px(width - 200.), px(155.)),
            None,
            Modifiers::default(),
        );
        settle(cx);
        // Capture the greeting after the pointer has rested on the portrait.
        for _ in 0..32 {
            cx.advance_clock(std::time::Duration::from_millis(75));
            cx.update_window(window, |_, w, app| w.simulate_next_frame(app))
                .expect("advance the avatar");
            cx.run_until_parked();
        }
    }
    // Let the notice open, or the dialog the click closed finish fading out.
    if matches!(
        scene.name,
        "settings_move_data_notice_open" | "settings_move_data_background"
    ) {
        cx.advance_clock(std::time::Duration::from_millis(550));
        settle(cx);
    }
    if let Some(hover) = scene.final_hover {
        cx.simulate_mouse_move(
            window,
            window_point(hover, width, height),
            None,
            Modifiers::default(),
        );
        settle(cx);
        cx.advance_clock(std::time::Duration::from_secs(1));
        settle(cx);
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

fn click(cx: &mut VisualTestAppContext, window: AnyWindowHandle, x: f32, y: f32) {
    let at = point(px(x), px(y));
    cx.simulate_mouse_move(window, at, None, Modifiers::default());
    cx.simulate_click(window, at, Modifiers::default());
    settle(cx);
}

/// Presses each key down then up, as a keyboard does: GPUI clicks a focused control on the
/// Enter or Space key-up, which `simulate_keystrokes` never sends.
fn press_keys(cx: &mut VisualTestAppContext, window: AnyWindowHandle, keys: &'static str) {
    for text in keys.split_whitespace() {
        let keystroke =
            gpui::Keystroke::parse(text).unwrap_or_else(|_| panic!("Invalid keystroke: {text}"));
        cx.dispatch_keystroke(window, keystroke.clone());
        cx.update_window(window, |_, window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
                cx,
            );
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

/// Four providers as people have them: two sign-ins, a CLI, and a router with hundreds of models.
fn setup_home_models(state: &mut AppState) {
    let profile = |id: &str, name: &str, kind: &str, model: &str| ProviderProfileSummary {
        id: id.to_owned(),
        name: name.to_owned(),
        provider_kind: kind.to_owned(),
        auth_method: None,
        base_url: None,
        default_model: model.to_owned(),
    };
    state.provider_profiles.extend([
        profile("cli:opencode", "OpenCode", "opencode", "big-pickle"),
        profile(
            "openrouter",
            "OpenRouter",
            "openrouter",
            "deepseek/deepseek-v4",
        ),
    ]);
    let efforts = ["low", "medium", "high"];
    let models = |list: serde_json::Value| -> Vec<AvailableModel> {
        serde_json::from_value(list).expect("models")
    };
    state.provider_models.insert(
        "codex-prolite".to_owned(),
        models(json!([
            { "id": "gpt-6.3-astra", "name": "GPT-6.3 Astra", "reasoning_efforts": efforts,
              "description": "Flagship for complex coding, design and research" },
            { "id": "gpt-6.2-astra", "name": "GPT-6.2 Astra", "reasoning_efforts": efforts },
            { "id": "gpt-6.2-sol", "name": "GPT-6.2 Sol", "reasoning_efforts": efforts },
        ])),
    );
    state.provider_models.insert(
        "claude-max".to_owned(),
        models(json!([
            { "id": "claude-opus-5-5", "name": "Claude Opus 5.5", "reasoning_efforts": efforts },
            { "id": "claude-sonnet-5-5", "name": "Claude Sonnet 5.5", "reasoning_efforts": efforts },
            { "id": "claude-haiku-5-5", "name": "Claude Haiku 5.5", "reasoning_efforts": [] },
        ])),
    );
    state.provider_models.insert(
        "cli:opencode".to_owned(),
        models(json!([
            { "id": "big-pickle", "name": "Big Pickle", "is_free": true },
            { "id": "kimi-k3", "name": "Kimi K3" },
        ])),
    );
    let mut router = vec![
        json!({ "id": "anthropic/claude-opus-5.5", "name": "Anthropic: Claude Opus 5.5", "released_at": 90 }),
        json!({ "id": "anthropic/claude-opus-4.6", "name": "Anthropic: Claude Opus 4.6", "released_at": 40 }),
        json!({ "id": "deepseek/deepseek-v4", "name": "DeepSeek: DeepSeek V4", "released_at": 80 }),
        json!({ "id": "google/gemini-3.5-pro", "name": "Google: Gemini 3.5 Pro", "released_at": 95 }),
        json!({ "id": "qwen/qwen3.5-coder-480b:free", "name": "Qwen: Qwen3.5 Coder 480B (free)", "is_free": true, "released_at": 92 }),
    ];
    router.extend((0..340).map(|n| {
        json!({ "id": format!("meta/llama-{n}b"), "name": format!("Meta: Llama 3.{} {n}B", n % 4) })
    }));
    state
        .provider_models
        .insert("openrouter".to_owned(), models(router.into()));
    for (bot, profile, model) in [
        ("main", "codex-prolite", "gpt-6.2-sol"),
        ("architect", "claude-max", "claude-opus-5-5"),
        ("builder", "claude-max", "claude-opus-5-5"),
        ("reviewer", "claude-max", "claude-opus-5-5"),
        ("build-lead", "openrouter", "google/gemini-3.5-pro"),
    ] {
        if let Some(agent) = state.agents.iter_mut().find(|agent| agent.id == bot) {
            agent.profile_id = Some(profile.to_owned());
            agent.model = Some(model.to_owned());
        }
    }
    if let Some(usage) = state
        .subscriptions
        .iter_mut()
        .find(|usage| usage.profile_id == "claude-max")
    {
        usage.windows[0].used_percent = 100.0;
        usage.windows[0].resets_at =
            Some((chrono::Utc::now() + chrono::Duration::minutes(95)).to_rfc3339());
    }
}

/// One provider did not answer, and one has not yet.
fn setup_home_models_failed(state: &mut AppState) {
    setup_home_models(state);
    state.provider_models.remove("claude-max");
    state.provider_models.remove("cli:opencode");
    state.failed_provider_models.insert("claude-max".to_owned());
    state.subscriptions.clear();
}

/// A widget with a tone alias (`warning`), an unknown tone, a misspelt name in an
/// expression and a node type the desktop does not have, then a ```ui fence with a tone alias.
fn setup_home_widgets(state: &mut AppState) {
    let text = "Here is the seat plan for Q4.";
    let rich: rushdino_desktop::models::RichContent = serde_json::from_value(json!({
        "fallbackText": text,
        "blocks": [
            { "type": "formatted_text", "text": text, "format": "markdown" },
            { "type": "ui_widget", "id": "ui:seat-plan", "title": "Seat plan",
              "summary": "12 seats at $20 a seat: $240 a month.",
              "spec": {
                "state": { "seats": 12, "price": 20 },
                "blocks": [
                    { "type": "row", "gap": 8, "children": [
                        { "type": "badge", "label": "Over budget", "tone": "warning" },
                        { "type": "badge", "label": "Q4 plan", "tone": "sparkly" }
                    ]},
                    { "type": "grid", "columns": 2, "children": [
                        { "type": "kpi", "label": "Monthly cost", "expr": "seats * price", "prefix": "$" },
                        { "type": "kpi", "label": "Yearly cost", "expr": "seats * prce * 12", "prefix": "$" }
                    ]},
                    { "type": "image", "url": "seat-plan.png" },
                    { "type": "slider", "state_key": "seats", "label": "Seats", "min": 1, "max": 50 }
                ]
              } }
        ]
    }))
    .expect("widget fixture");
    let fenced = "The same note as a fenced view:\n\n```ui\ntitle: Budget note\nblocks:\n  - type: callout\n    title: Heads up\n    text: Budget is tight this quarter.\n    tone: warn\n```";
    state.messages = Arc::new(vec![
        message(
            "w1",
            ChatRole::User,
            "Plan the seats for Q4",
            "2026-12-19T09:00:00Z",
        ),
        ChatMessage {
            rich_content: Some(rich),
            ..message("w2", ChatRole::Assistant, text, "2026-12-19T09:00:20Z")
        },
        message("w3", ChatRole::Assistant, fenced, "2026-12-19T09:00:40Z"),
    ]);
}

/// A widget that reads a Space file for its chart and table, with copy and open buttons, and
/// a fenced view whose button sends.
fn setup_home_widgets_data(state: &mut AppState) {
    let sales = "rushdino://space/space-1/reports%2Fsales.csv";
    rushdino_desktop::native_ui::sources::fixture_source(
        sales,
        "month,revenue,cost\nJul,1200,800\nAug,1450,820\nSep,1380,900\n",
    );
    let text = "Here is Q3 from reports/sales.csv.";
    let rich: rushdino_desktop::models::RichContent = serde_json::from_value(json!({
        "fallbackText": text,
        "blocks": [
            { "type": "formatted_text", "text": text, "format": "markdown" },
            { "type": "ui_widget", "id": "ui:q3-sales", "title": "Q3 sales",
              "summary": "Revenue rose from $1,200 in July to $1,380 in September.",
              "spec": {
                "blocks": [
                    { "type": "chart", "kind": "line", "file": sales, "x": "month",
                      "series": [{ "column": "revenue", "tone": "accent" }, { "column": "cost" }],
                      "prefix": "$", "height": 150 },
                    { "type": "table", "file": sales, "columns": ["month", "revenue"], "sortable": true },
                    { "type": "row", "gap": 8, "children": [
                        { "type": "button", "label": "Open sales.csv", "action": { "open": sales } },
                        { "type": "button", "label": "Copy the query", "style": "ghost",
                          "action": { "copy": "SELECT month, revenue FROM sales" } }
                    ]}
                ]
              } }
        ]
    }))
    .expect("widget fixture");
    let fenced = "One more step:\n\n```ui\ntitle: Next step\nblocks:\n  - type: callout\n    text: Q4 needs a plan before October 15.\n    tone: accent\n  - type: button\n    label: Draft the Q4 plan\n    action: Draft the Q4 plan from reports/sales.csv\n    style: primary\n```";
    state.messages = Arc::new(vec![
        message(
            "d1",
            ChatRole::User,
            "Show me Q3 sales",
            "2026-12-19T09:00:00Z",
        ),
        ChatMessage {
            rich_content: Some(rich),
            ..message("d2", ChatRole::Assistant, text, "2026-12-19T09:00:20Z")
        },
        message("d3", ChatRole::Assistant, fenced, "2026-12-19T09:00:40Z"),
    ]);
}

// Cover every persisted shape and palette color in the actual home roster. Dino retains
// its default avatar; idle peers show their stored expressions rather than presence faces.
fn setup_avatar_roster<const OFFSET: usize>(state: &mut AppState) {
    use rushdino_dino::{Expression, Species};

    state.agents.truncate(1);
    let expressions = Expression::ALL
        .into_iter()
        .filter(|e| *e != Expression::Happy);
    for ((shape, color), expression) in Species::ALL
        .into_iter()
        .zip(theme::BOT_AVATAR_COLORS)
        .zip(expressions)
        .skip(OFFSET)
        .take(8)
    {
        let mut agent = fixture_agent(shape.as_str(), shape.name(), "", None, None);
        agent.avatar = Some(json!({
            "shape": shape.as_str(), "color": color.id, "expression": expression.as_str()
        }));
        state.agents.push(agent);
    }
}

/// A subscription whose 5-hour and weekly windows have `used` percent used and `elapsed`
/// percent of their time passed now (resets_at placed from the wall clock).
fn quota_sub(
    id: &str,
    name: &str,
    provider: &str,
    five_hour: (f64, f64),
    weekly: (f64, f64),
) -> SubscriptionMetrics {
    let window = |id: &str, label: &str, mins: i64, (used, elapsed): (f64, f64)| QuotaWindow {
        id: id.to_owned(),
        label: label.to_owned(),
        used_percent: used,
        window_duration_mins: Some(mins),
        resets_at: Some(
            (chrono::Utc::now()
                + chrono::Duration::seconds((mins as f64 * 60.0 * (1.0 - elapsed / 100.0)) as i64))
            .to_rfc3339(),
        ),
    };
    SubscriptionMetrics {
        profile_id: id.to_owned(),
        profile_name: name.to_owned(),
        provider: provider.to_owned(),
        plan_type: None,
        status: "available".to_owned(),
        observed_at: None,
        error: None,
        windows: vec![
            window("anthropic.five_hour", "Current session", 300, five_hour),
            window("anthropic.seven_day", "Weekly", 10080, weekly),
        ],
        credits: None,
    }
}

fn setup_quota_states(state: &mut AppState) {
    state.subscriptions = vec![
        quota_sub("q-fine", "Claude", "anthropic", (20.0, 50.0), (30.0, 40.0)),
        quota_sub("q-pace", "Codex", "openai", (45.0, 40.0), (28.0, 60.0)),
        quota_sub(
            "q-low",
            "Claude low",
            "anthropic",
            (92.0, 60.0),
            (50.0, 50.0),
        ),
        quota_sub("q-out", "Codex out", "openai", (100.0, 60.0), (60.0, 50.0)),
    ];
}

fn setup_quota_exhausted_bots(state: &mut AppState) {
    setup_home(state);
    state.subscriptions = vec![
        quota_sub(
            "cli:claude",
            "Claude Code",
            "anthropic",
            (20.0, 50.0),
            (30.0, 40.0),
        ),
        quota_sub(
            "cli:codex",
            "OpenAI Codex",
            "openai",
            (100.0, 60.0),
            (60.0, 50.0),
        ),
    ];
    state.capabilities = Some(
        serde_json::from_value(
            json!({"activeProvider": "openai", "effectiveProfileId": "cli:codex"}),
        )
        .expect("capabilities fixture"),
    );
    let pin = |agent: &mut AgentSummary, profile: &str| {
        agent.profile_id = Some(profile.to_owned());
        agent.model = agent.resolved_model.clone();
        agent.model_source = Some("pinned".to_owned());
    };
    for agent in &mut state.agents {
        match agent.id.as_str() {
            // Dino stays unpinned: it follows the default connection (Codex).
            "main" => {}
            "builder" => pin(agent, "cli:codex"),
            "architect" => pin(agent, "cli:claude"),
            _ => {
                agent.resolved_model = Some("deepseek/deepseek-v4".to_owned());
                pin(agent, "openrouter-key");
            }
        }
    }
}

fn dev_trace() -> serde_json::Value {
    let span = |id: &str,
                parent: Option<&str>,
                kind: &str,
                name: &str,
                status: &str,
                start: &str,
                ms: Option<i64>| {
        json!({ "spanId": id, "traceId": "trace-7f3a9c2e41", "parentSpanId": parent, "kind": kind, "name": name,
            "status": status, "conversationId": "desktop", "agentId": "main", "startedAt": start, "durationMs": ms,
            "endedAt": ms.map(|_| "2026-11-29T18:02:29Z") })
    };
    let mut root = span(
        "root",
        None,
        "turn",
        "chat turn",
        "error",
        "2026-11-29T18:02:00Z",
        Some(29_400),
    );
    root["provider"] = json!("openai");
    root["model"] = json!("gpt-6.2-sol");
    root["attributes"] = json!({ "causedBySpanId": "tool2" });
    root["failureClass"] = json!("tool_failed");
    let mut llm = span(
        "llm1",
        Some("root"),
        "llm_call",
        "chat",
        "ok",
        "2026-11-29T18:02:00Z",
        Some(6_200),
    );
    for (k, v) in [
        ("provider", json!("openai")),
        ("model", json!("gpt-6.2-sol")),
        ("authMethod", json!("subscription")),
        ("promptTokens", json!(182_400)),
        ("completionTokens", json!(1_240)),
        ("cacheReadTokens", json!(151_000)),
        ("cacheWriteTokens", json!(2_100)),
        ("costMicroUsd", json!(41_250)),
        ("inputExcerpt", json!("User: thử kiểm tra lại xem")),
        ("outputExcerpt", json!("Calling shell: git worktree list")),
        (
            "attributes",
            json!({ "purpose": "chat", "breakdownScaled": true, "promptBreakdown": {
            "l1Static": 9_800, "l2Slow": 14_200, "l3Fast": 2_400, "toolDefinitions": { "total": 31_000 },
            "history": 96_000, "ephemeralContext": 3_000, "toolResults": 25_000, "unattributed": 1_000 } }),
        ),
    ] {
        llm[k] = v;
    }
    let mut llm2 = span(
        "llm2",
        Some("root"),
        "llm_call",
        "tool loop",
        "ok",
        "2026-11-29T18:02:12Z",
        Some(3_100),
    );
    llm2["promptTokens"] = json!(184_100);
    llm2["completionTokens"] = json!(310);
    let mut tool2 = span(
        "tool2",
        Some("root"),
        "tool_call",
        "shell",
        "error",
        "2026-11-29T18:02:16Z",
        Some(12_800),
    );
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
    for m in Arc::make_mut(&mut state.messages)
        .iter_mut()
        .filter(|m| m.role == ChatRole::Assistant)
    {
        m.trace_id = Some("trace-7f3a9c2e41".to_owned());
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
    set_run(
        state,
        ConversationRun {
            trace_id: Some("trace-0c9d".to_owned()),
            ..run("running", None, Some("shell"))
        },
    );
}

fn setup_home_dev_trace(state: &mut AppState) {
    setup_home_dev_with(state, json!({ "openTrace": "trace-7f3a9c2e41" }));
}

fn setup_home_dev_trace_failures(state: &mut AppState) {
    setup_home_dev_with(
        state,
        json!({ "openTrace": "trace-7f3a9c2e41", "traceFilter": "Failures" }),
    );
}

fn setup_home_dev_trace_error(state: &mut AppState) {
    setup_home_dev_with(
        state,
        json!({ "openTrace": "x", "trace": null, "traceError": "Server returned HTTP 404: trace x not found" }),
    );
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

/// A bot reply with Markdown tables: rounded frame corners on the bubble fill, a header row
/// that reads apart from the body, and a wide table that has to fit the bubble.
fn setup_home_table(state: &mut AppState) {
    state.messages = Arc::new(vec![
        message(
            "t1",
            ChatRole::User,
            "kiểm tra sức khỏe server giúp anh",
            "2026-12-13T05:40:00Z",
        ),
        message(
            "t2",
            ChatRole::Assistant,
            "Server đang chạy ổn, chỉ còn lỗi xác thực qua CLI.\n\n\
| Hạng mục | Kết quả | Trạng thái |\n\
| --- | --- | --- |\n\
| RushDino Server | Healthy | Ổn |\n\
| Uptime | 25 phút | Mới khởi động |\n\
| CPU | Giới hạn tương đương 8 core, chưa bị throttling | Ổn |\n\
| RAM | 318 MB / 8 GB (4%) | Ổn |\n\
| API xác thực qua CLI | `401 Invalid signature` | Lỗi |\n\n\
Các bot đang chạy:\n\n\
| Bot | Model | Phiên | Bắt đầu | Token vào | Token ra | Chi phí |\n\
| --- | --- | ---: | --- | ---: | ---: | ---: |\n\
| Architect | claude-opus-5-5 | 3 | 05:12 | 182,340 | 12,904 | $4.21 |\n\
| Builder | gpt-5.5-codex | 7 | 05:20 | 96,118 | 30,552 | $1.87 |",
            "2026-12-13T05:40:20Z",
        ),
    ]);
}

/// A table with more text than the chat is wide: it scrolls sideways instead of squeezing its
/// columns, and the same records as JSON in their data card.
fn setup_home_table_wide(state: &mut AppState) {
    state.messages = Arc::new(vec![
        message(
            "tw1",
            ChatRole::User,
            "so sánh giúp anh các gói triển khai server",
            "2026-12-22T03:10:00Z",
        ),
        message(
            "tw2",
            ChatRole::Assistant,
            "Đây là bốn cách chạy server, kèm việc phải làm và rủi ro chính:\n\n\
| Cách chạy | Phù hợp khi | Cần chuẩn bị | Rủi ro chính | Chi phí tháng | Độ trễ |\n\
| --- | --- | --- | --- | ---: | ---: |\n\
| Máy cá nhân | Chỉ một người dùng, máy luôn bật | Không cần gì thêm, app tự chạy server | Tắt máy là bot dừng, việc theo lịch bị lỡ | $0 | 2 ms |\n\
| Railway | Muốn chạy liên tục mà không tự quản máy | Token deploy, volume cho `data.db`, tên miền | Quên gắn volume thì mất dữ liệu sau mỗi lần deploy | $5.20 | 48 ms |\n\
| VPS riêng | Cần toàn quyền với máy và mạng | Docker, HTTPS, sao lưu hằng ngày | Tự cập nhật bản vá, tự theo dõi ổ đĩa | $12.00 | 31 ms |\n\
| Mac mini ở nhà | Có sẵn máy, cần chạy công cụ macOS | Mở cổng HTTPS, chống ngủ | Mất điện hoặc mất mạng ở nhà | $3.10 | 9 ms |\n\n\
Dữ liệu gốc:\n\n\
```json\n\
[{\"name\":\"Railway\",\"region\":\"asia-southeast1\",\"image\":\"ghcr.io/kienhaminh/dinobot:latest\",\"volume\":\"/data\",\"cpu\":2,\"memory_mb\":1024,\"last_deploy\":\"2026-12-22T02:41:09Z\"},\n\
{\"name\":\"VPS\",\"region\":\"sgp1\",\"image\":\"ghcr.io/kienhaminh/dinobot:latest\",\"volume\":null,\"cpu\":4,\"memory_mb\":8192,\"last_deploy\":\"2026-12-20T11:05:44Z\"}]\n\
```",
            "2026-12-22T03:10:20Z",
        ),
    ]);
}

/// Data and a diagram in a reply: a CSV, one YAML record and a flowchart.
fn setup_home_data(state: &mut AppState) {
    state.messages = Arc::new(vec![message(
        "da1",
        ChatRole::Assistant,
        "Chi phí ba tháng qua:\n\n\
```csv\n\
month,runs,cost\n\
October,182,$41.20\n\
November,240,$58.75\n\
December,96,$22.10\n\
```\n\n\
Cấu hình đang chạy:\n\n\
```yaml\n\
service: dinobot\n\
region: asia-southeast1\n\
replicas: 1\n\
volume:\n  mount: /data\n  size_gb: 5\n\
```\n\n\
Luồng triển khai:\n\n\
```mermaid\n\
flowchart LR\n  A[Push] --> B[Build image] --> C{Checks pass?}\n  C -->|yes| D[Deploy]\n  C -->|no| E[Tell Dino]\n\
```",
        "2026-12-22T04:10:00Z",
    )]);
}

/// A table both longer and wider than any window.
fn setup_home_table_long(state: &mut AppState) {
    let mut table = String::from(
        "Bốn mươi lần chạy gần nhất:\n\n\
| # | Bot | Việc đang làm | Model | Bắt đầu | Thời gian | Token vào | Token ra | Chi phí | Kết quả |\n\
| ---: | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |\n",
    );
    for run in 1..=40 {
        table.push_str(&format!(
            "| {run} | {} | Kiểm tra lại các bài test của phần giao diện sau lần sửa thứ {run} | claude-opus-5-5 | 2026-12-22 {:02}:{:02} | {} phút | {},340 | {},904 | ${}.21 | {} |\n",
            if run % 2 == 0 { "Architect" } else { "Builder" },
            run / 4,
            run % 60,
            run % 9 + 1,
            100 + run,
            10 + run,
            run % 7,
            if run % 5 == 0 { "Lỗi ở bước cài đặt, đã tự chạy lại một lần" } else { "Xong" },
        ));
    }
    state.messages = Arc::new(vec![
        message(
            "tl1",
            ChatRole::User,
            "liệt kê các lần chạy gần đây",
            "2026-12-22T03:20:00Z",
        ),
        message("tl2", ChatRole::Assistant, &table, "2026-12-22T03:20:20Z"),
    ]);
}

fn setup_home_sources(state: &mut AppState) {
    state.messages = Arc::new(vec![
        message(
            "s1",
            ChatRole::User,
            "VAI-1.3 có gì đặc biệt?",
            "2026-12-21T08:30:00Z",
        ),
        message(
            "s2",
            ChatRole::Assistant,
            "**1. VAI-1.3 có gì đặc biệt?**\n\n\
| Thông số | VAI-1.3 |\n\
| --- | --- |\n\
| Nhà phát triển | Viettel AI phối hợp NVIDIA |\n\
| Mô hình nền | Nemotron 3 Super 120B-A12B Base |\n\
| Tổng tham số | 120 tỷ |\n\
| Tham số kích hoạt mỗi token | 12 tỷ |\n\
| Ngữ cảnh trong giai đoạn huấn luyện | 128K |\n\n\
Điểm đáng ghi nhận là họ lấy mô hình Base rồi xây lại quy trình huấn luyện tiếp theo.\n\n\
**Nguồn tham khảo:**\n\n\
[Viettel AI & NVIDIA – VAI-1.3: Sovereign Vietnamese LLMs](https://arxiv.org/abs/2612.05507)\n\n\
[NVIDIA Nemotron 3 Super – Model Card](https://huggingface.co/nvidia/NVIDIA-Nemotron-3-Super-120B-A12B-BF16)\n\n\
[So sánh sáu benchmark với các mô hình quốc tế](https://asiadaily.org/news/22305)\n\n\
[Đánh giá VAI-1.3 trên dữ liệu pháp luật Việt Nam](https://asiadaily.org/news/23183)",
            "2026-12-21T08:30:20Z",
        ),
    ]);
}

fn setup_home_web_image(state: &mut AppState) {
    state.messages = Arc::new(vec![
        message(
            "w1",
            ChatRole::User,
            "Show me the build chart",
            "2026-12-18T07:40:00Z",
        ),
        message(
            "w2",
            ChatRole::Assistant,
            "Here is the chart from the CI dashboard:\n\n\
![Build times, last 30 days](https://ci.example.com/charts/build-times.png)\n\n\
The badge ![status](https://img.shields.io/badge/ci-passing-green.svg) says the last run passed.",
            "2026-12-18T07:40:20Z",
        ),
    ]);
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

/// Dino leads Architect, Builder and Reviewer through a blocked fix: many bot messages between
/// few replies, two of them bot-started turns.
fn setup_home_team_traffic(state: &mut AppState) {
    let at = |time: &str| format!("2026-12-18T{time}Z");
    let wake = |id: &str, from: &str, time: &str| {
        message(
            id,
            ChatRole::User,
            &format!(
                "[Started by agent {from}, not the user]\n\nIncoming team message from `{from}`."
            ),
            &at(time),
        )
    };
    state.messages = Arc::new(vec![
        message(
            "q0",
            ChatRole::Assistant,
            "Em đã giao Architect và Builder sửa 4 lỗi P1, Reviewer sẽ kiểm tra sau.",
            &at("21:10:00"),
        ),
        message(
            "q1",
            ChatRole::User,
            "xong chưa sao không thấy báo cáo gì cả thế",
            &at("21:23:00"),
        ),
        message(
            "q2",
            ChatRole::Assistant,
            "Xin lỗi anh vì để anh chờ gần 40 phút. Chưa xong ạ: Builder bị chặn quyền ghi code, yêu cầu cấp quyền đã hết hạn sau 30 phút. **Cả 4 lỗi P1 vẫn chưa được sửa.**\n\nEm đã yêu cầu Architect cho Builder gửi lại yêu cầu cấp quyền giới hạn trong 6 file Rust.",
            &at("21:23:30"),
        ),
        wake("q3", "architect", "21:23:45"),
        message(
            "q4",
            ChatRole::Assistant,
            "Architect đã yêu cầu Builder gửi lại yêu cầu cấp quyền. Em sẽ báo anh ngay nếu team gặp vướng mắc tiếp.",
            &at("21:23:50"),
        ),
        wake("q5", "architect", "21:47:10"),
        message(
            "q6",
            ChatRole::Assistant,
            "Server vừa khởi động lại làm gián đoạn công việc của Builder. Phần sửa RPC và đồng bộ skill vẫn còn trong 4 file, nhưng chưa kiểm thử xong.",
            &at("21:50:00"),
        ),
        wake("q7", "builder", "21:50:40"),
        message(
            "q8",
            ChatRole::Assistant,
            "Sau khi server khởi động lại, Builder không xác nhận được quyền ghi còn hiệu lực. Em đã giao Reviewer review trước 4 file đã sửa.",
            &at("21:51:00"),
        ),
        wake("q9", "reviewer", "21:51:25"),
        message(
            "q10",
            ChatRole::Assistant,
            "Reviewer phát hiện bản sửa đồng bộ skill vẫn có thể ghi đè chỉnh sửa của người dùng. Team vẫn đang chờ quyền ghi code anh nhé.",
            &at("21:51:40"),
        ),
    ]);
    let note = |id: &str, from: &str, to: &str, text: &str, time: &str| {
        team_message(id, from, to, text, &at(time), "processed")
    };
    state.team_activity = vec![
        note(
            "n1",
            "main",
            "architect",
            "Sửa lỗi P1 trong RPC và đồng bộ skill.",
            "21:10:20",
        ),
        note(
            "n2",
            "main",
            "builder",
            "Sửa phần desktop của 4 lỗi P1.",
            "21:10:21",
        ),
        note(
            "n3",
            "main",
            "architect",
            "Builder bị chặn quyền ghi. Kiểm tra giúp vì sao yêu cầu cấp quyền hết hạn.",
            "21:23:10",
        ),
        note(
            "n4",
            "main",
            "builder",
            "Gửi lại yêu cầu cấp quyền, chỉ trong 6 file Rust.",
            "21:23:35",
        ),
        note(
            "n5",
            "architect",
            "main",
            "Đã nhắc Builder gửi lại yêu cầu cấp quyền giới hạn trong 6 file Rust.",
            "21:23:40",
        ),
        note(
            "n6",
            "main",
            "architect",
            "Server vừa khởi động lại. Quyền ghi của Builder còn hiệu lực không?",
            "21:45:00",
        ),
        note(
            "n7",
            "architect",
            "main",
            "Quyền ghi đã mất sau khi server khởi động lại.",
            "21:47:00",
        ),
        note(
            "n8",
            "main",
            "builder",
            "Tiếp tục phần desktop ngay khi có quyền lại.",
            "21:48:00",
        ),
        note(
            "n9",
            "builder",
            "main",
            "Không xác nhận được quyền ghi còn hiệu lực.",
            "21:50:30",
        ),
        note(
            "n10",
            "main",
            "reviewer",
            "Review trước 4 file đã sửa.",
            "21:50:50",
        ),
        note(
            "n11",
            "main",
            "architect",
            "Chờ review của Reviewer.",
            "21:50:51",
        ),
        note(
            "n12",
            "main",
            "builder",
            "Dừng sửa tới khi có quyền.",
            "21:50:52",
        ),
        note(
            "n13",
            "reviewer",
            "main",
            "Bản sửa đồng bộ skill vẫn có thể ghi đè chỉnh sửa của người dùng.",
            "21:51:20",
        ),
    ];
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
                    "description": "Both have stopped bots and old worktrees.",
                    "fields": [{
                        "name": "answer",
                        "label": "Answer",
                        "type": "select",
                        "required": true,
                        "options": [
                            { "label": "RushDino-bots", "value": "RushDino-bots",
                              "description": "3 stopped bots, 1.2 GB of worktrees", "recommended": true },
                            { "label": "RushDino-selfdev", "value": "RushDino-selfdev",
                              "description": "1 stopped bot" },
                            { "label": "Both", "value": "Both" }
                        ]
                    }]
                }
            },
            "createdAt": "2026-11-29T18:02:00Z"
        }),
    );
}

fn paused_request(
    id: &str,
    verdict: &str,
    summary: &str,
    detail: Option<&str>,
) -> serde_json::Value {
    let mut paused = json!({
        "botName": "Scout",
        "routine": "Morning inbox sweep",
        "verdict": verdict,
        "summary": summary,
        "steps": 100,
        "fieldName": "choice",
        "keepGoingValue": "keep_going",
        "stopValue": "stop"
    });
    match (verdict, detail) {
        ("found", Some(detail)) => paused["found"] = json!(detail),
        ("looping", Some(detail)) => paused["repeated"] = json!(detail),
        _ => {}
    }
    let title = match verdict {
        "found" => "Here's what I found",
        "looping" => "Something's wrong",
        _ => "Keep going?",
    };
    json!({
        "requestId": id,
        "agentId": "scout",
        "conversationId": "desktop",
        "runId": "run-routine",
        "paused": paused,
        "payload": {
            "spec": {
                "kind": "question",
                "version": 1,
                "title": title,
                "fields": [{
                    "name": "choice",
                    "label": "Answer",
                    "type": "radio",
                    "required": true,
                    "options": [
                        { "label": "Keep going", "value": "keep_going" },
                        { "label": "Stop here", "value": "stop" }
                    ]
                }]
            }
        },
        "createdAt": "2026-11-29T18:02:00Z"
    })
}

fn setup_home_paused_run(state: &mut AppState) {
    short_transcript(state);
    set_requests(
        state,
        paused_request(
            "req-paused",
            "progressing",
            "Sorted 38 of 52 unread threads; the rest are newsletters and two client threads.",
            None,
        ),
    );
}

fn setup_home_paused_found(state: &mut AppState) {
    short_transcript(state);
    set_requests(
        state,
        paused_request(
            "req-paused-found",
            "found",
            "Checked every invoice thread from this week.",
            Some(
                "Three invoices are overdue: Acme (12 days), Northwind (5 days) and Globex (2 days). Drafts for all three reminders are ready.",
            ),
        ),
    );
}

fn setup_home_needs_you(state: &mut AppState) {
    short_transcript(state);
    let now = chrono::Utc::now();
    let at = |mins: i64| (now - chrono::Duration::minutes(mins)).to_rfc3339();
    let mut paused = paused_request(
        "req-paused",
        "looping",
        "Opened the billing dashboard six times without finding the export.",
        Some("Clicking Export in the billing dashboard, which returns to the same page."),
    );
    paused["createdAt"] = json!(at(2));
    let question = json!({
        "requestId": "req-question",
        "conversationId": "desktop",
        "runId": "run-2",
        "payload": { "spec": { "kind": "question", "version": 1,
            "title": "Which session should I clean up first?",
            "fields": [{ "name": "session", "label": "Session", "type": "select", "required": true,
                "options": [{ "label": "RushDino-bots", "value": "a" }, { "label": "Both", "value": "both" }] }] } },
        "createdAt": at(70)
    });
    state.needs_you = [paused, question]
        .into_iter()
        .map(|request| serde_json::from_value(request).expect("valid needs-you fixture"))
        .collect();
    state.needs_you_open = true;
}

fn setup_home_question_multi(state: &mut AppState) {
    short_transcript(state);
    set_run(state, run("awaiting_input", None, None));
    set_requests(
        state,
        json!({
            "requestId": "req-multi",
            "conversationId": "desktop",
            "runId": "run-1",
            "payload": {
                "spec": {
                    "kind": "question",
                    "version": 1,
                    "title": "Which checks should run before I merge?",
                    "fields": [{
                        "name": "answer",
                        "label": "Answer",
                        "type": "multiselect",
                        "required": true,
                        "options": [
                            { "label": "Unit tests", "value": "Unit tests", "recommended": true },
                            { "label": "Clippy", "value": "Clippy" },
                            { "label": "Desktop screenshots", "value": "Desktop screenshots",
                              "description": "Takes about 11 minutes" }
                        ]
                    }]
                }
            },
            "createdAt": "2026-11-29T18:02:00Z"
        }),
    );
}

fn setup_home_question_reply(state: &mut AppState) {
    short_transcript(state);
    set_run(state, run("awaiting_input", None, None));
    set_requests(
        state,
        json!({
            "requestId": "req-reply",
            "conversationId": "desktop",
            "runId": "run-1",
            "payload": {
                "spec": {
                    "kind": "question",
                    "version": 1,
                    "title": "Project name",
                    "description": "The name Linear shows for the new project. Linear asks this for Dino.",
                    "cancelLabel": "Decline",
                    "fields": [{
                        "name": "name",
                        "label": "Project name",
                        "type": "text",
                        "required": true
                    }]
                }
            },
            "createdAt": "2026-11-29T18:02:00Z"
        }),
    );
}

fn setup_home_computer(state: &mut AppState) {
    short_transcript(state);
    set_run(state, run("awaiting_input", None, None));
    set_requests(
        state,
        json!({
            "requestId": "req-computer",
            "conversationId": "desktop",
            "runId": "run-1",
            "computer": { "kind": "read", "path": "~/Downloads/invoice-1182.pdf", "offset": 0, "limit": 200 },
            "payload": {
                "spec": {
                    "kind": "question",
                    "version": 1,
                    "title": "Share a file",
                    "fields": []
                }
            },
            "createdAt": "2026-11-29T18:02:00Z"
        }),
    );
}

fn setup_member_queue(state: &mut AppState) {
    setup_home_bot(state);
    for (id, title, status, priority) in [
        ("w1", "Verify migration rollback", "in_progress", "high"),
        ("w2", "Document the schema changes", "todo", "medium"),
        ("w3", "Check index coverage", "todo", "high"),
        ("w4", "Confirm the lock order", "needs_you", "high"),
    ] {
        state.bot_tasks.push(BotTask {
            id: id.into(),
            title: title.into(),
            status: status.into(),
            priority: priority.into(),
            assigned_agent: Some("architect".into()),
            ..Default::default()
        });
    }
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

/// What a server switch leaves before the new server's data arrives: the old server's data is
/// gone and the new server answers nothing yet.
fn clear_server_data(state: &mut AppState) {
    state.conversations.clear();
    state.agents.clear();
    state.agents_loaded = false;
    state.messages_loaded = false;
    state.messages = Arc::new(Vec::new());
    state.conversation_state = None;
    state.team_activity.clear();
    state.direct_bot_messages.clear();
    state.bot_tasks.clear();
    state.work_loaded = false;
    state.subscriptions.clear();
    state.capabilities = None;
    state.provider_profiles.clear();
    state.telegram_status.clear();
    state.spaces = Default::default();
}

fn setup_home_connecting_fresh(state: &mut AppState) {
    clear_server_data(state);
    state.server_status = ServerStatus::Starting;
    state.feed_connected = false;
}

fn setup_home_loading(state: &mut AppState) {
    clear_server_data(state);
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

fn setup_home_provider_error(state: &mut AppState) {
    state.last_error = Some(
        "provider error: Connect your ChatGPT or Claude subscription in Settings → Providers to \
         enable chat on this server."
            .to_owned(),
    );
}

/// A fresh install: Main alone, and a server with no subscription or signed-in coding CLI.
fn setup_home_needs_provider(state: &mut AppState) {
    setup_home_empty(state);
    state.agents.retain(|agent| agent.id == "main");
    state.subscriptions.clear();
    let mut health = state.health.clone().expect("seeded health");
    health.chat_ready = Some(false);
    health.connection_required = Some(true);
    health.provider = Some("unavailable".to_owned());
    health.effective_profile_id = None;
    state.health = Some(health.clone());
    state.server_status = ServerStatus::Ready(health);
}

fn setup_server_connect(state: &mut AppState) {
    #[cfg(target_os = "macos")]
    {
        state.local_discovered = None;
        state.local_data_folder = None;
    }
    state.active_server = None;
    state.server_status = ServerStatus::Unconfigured;
    state.local_binary_available = true;
    state.saved_servers = SavedServers {
        local_home_id: None,
        active_profile_id: None,
        profiles: vec![
            ServerProfile {
                id: "remote-1".to_owned(),
                name: "Railway Studio".to_owned(),
                kind: ServerKind::Remote,
                api_url: Some("https://rushdino.example.com".to_owned()),
                last_connected_at: None,
                cert_sha256: None,
            },
            ServerProfile {
                id: "local".to_owned(),
                name: "This computer".to_owned(),
                kind: ServerKind::Local,
                api_url: None,
                last_connected_at: None,
                cert_sha256: None,
            },
        ],
    };
}

/// The app on this computer's server with the dialog open over it, about to switch.
fn setup_server_connect_switching(state: &mut AppState) {
    let status = state.server_status.clone();
    let active = state.active_server.clone();
    setup_server_connect(state);
    state.server_status = status;
    state.active_server = active;
    state.saved_servers.active_profile_id = Some("local".into());
    state.show_server_connect = true;
}

fn setup_first_connect(state: &mut AppState) {
    setup_server_connect(state);
    state.saved_servers.profiles.clear();
    state.local_binary_available = false;
}

fn setup_switch_server(state: &mut AppState) {
    setup_settings_server(state);
    state.show_server_connect = true;
}

fn setup_server_connect_waiting(state: &mut AppState) {
    setup_server_connect(state);
    connect_snapshot::set_waiting(Some((
        "https://rushdino.example.com".to_owned(),
        "K7M-9P2".to_owned(),
    )));
}

/// The Board with more bots than the filter menu shows at once.
fn setup_board_many_bots(state: &mut AppState) {
    setup_board(state);
    for (id, name) in [
        ("scout", "Scout"),
        ("tester", "Tester"),
        ("writer", "Writer"),
        ("designer", "Designer"),
        ("experimenter", "Experimenter"),
    ] {
        state.agents.push(fixture_agent(id, name, "", None, None));
    }
}

/// Centre of the Board header's page `index` (Board, List, Archived); in a small window the row
/// starts past the window controls.
fn board_page_x(w: f32, index: usize) -> f32 {
    let first = if w < 1000. { 226. } else { 402. };
    first + [0., 48., 110.][index]
}

fn board_start(w: f32) -> f32 {
    if w < 1000. { 0. } else { 296. }
}

fn setup_board(state: &mut AppState) {
    state.active_section = NavSection::Board;
    let task = |id: &str,
                title: &str,
                status: &str,
                priority: &str,
                agent: Option<&str>,
                position: i64| BotTask {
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
            description: "Dark mode for the Board columns and dialog, matching the mock.".to_owned(),
            expected_proof: Some("https://github.com/rushdino/rushdino/pull/493".to_owned()),
            labels: vec!["desktop".to_owned(), "build:3e8379".to_owned()],
            ..task("b1", "Dark mode for Board", "todo", "medium", Some("main"), 0)
        },
        BotTask {
            description: "Show how to import local files into My Space and organize them in folders.".to_owned(),
            labels: vec!["docs".to_owned(), "office:p-install".to_owned()],
            ..task("7df50b2d-0c07-4715-9b68-b11b63edd59c", "Write docs for importing files into My Space", "todo", "low", Some("linh-nguyen"), 1)
        },
        task("b3", "Plan Q1 roadmap", "todo", "high", None, 2),
        BotTask {
            description: "Retry with backoff after a 503, then switch to the fallback model and record which one answered.".to_owned(),
            labels: vec!["build:3e8379".to_owned()],
            ..task("p1", "Retry provider after 503", "in_progress", "urgent", Some("builder"), 0)
        },
        BotTask {
            labels: vec!["release".to_owned()],
            ..task("db67c7c2-08a1-480e-b0da-f24abcba2e12", "Draft release notes 0.9.2", "in_progress", "medium", Some("linh-nguyen"), 1)
        },
        BotTask {
            description: "The send button stays enabled during upload, and ⌘↵ sends twice while the IME is composing.".to_owned(),
            evidence: vec!["https://github.com/rushdino/rushdino/pull/482".to_owned()],
            labels: vec!["web".to_owned(), "build:de84b4".to_owned(), "build-thread:ime".to_owned()],
            comment_count: 1,
            needs_operator_reply: true,
            origin_group_id:Some("desktop".into()),group_name:Some("Desktop".into()),space_id:Some("app".into()),space_name:Some("App".into()),
            ..task("r1", "Fix 2 bugs from the PR #482 review", "needs_you", "high", Some("reviewer"), 0)
        },
        BotTask {
            description: "Needs the operator to confirm the lock order before it runs.".to_owned(),
            expected_proof: Some("Migration dry run passes".to_owned()),
            ..task("k1", "Migrate bots to SQLite", "in_progress", "high", Some("architect"), 0)
        },
        BotTask {
            completed_at: Some(done_today),
            evidence: vec!["https://github.com/rushdino/rushdino/pull/474".into()],
            summary: Some("Reconnected the event stream using the last acknowledged cursor.".into()),
            labels: vec!["build:3e8379".to_owned()],
            ..task("d1", "Fix SSE reconnect cursor", "completed", "medium", Some("builder"), 0)
        },
        BotTask {
            archived_at: Some("2026-12-06T17:20:00Z".into()),
            completed_at: Some("2026-11-29T17:20:00Z".to_owned()),
            created_by: "operator".to_owned(),
            ..task("d2", "Review PR #482", "completed", "low", Some("reviewer"), 1)
        },
    ];
    state.board_pulls = serde_json::from_value(board_pulls()).expect("valid pull request fixture");
}

/// GitHub status for the pull requests linked to the board's tasks.
fn board_pulls() -> serde_json::Value {
    json!({
        "account": {"login": "rushdino-dev", "source": "github_cli"},
        "pulls": {
            "https://github.com/rushdino/rushdino/pull/482": {
                "url": "https://github.com/rushdino/rushdino/pull/482", "number": 482,
                "title": "Guard uploads and IME Enter in the composer", "stage": "open",
                "checks": "failing", "review": "review_required", "merge": "blocked",
                "author": "rushdino-dev", "yours": true, "base": "dev", "head": "fix/ime-enter"
            },
            "https://github.com/rushdino/rushdino/pull/474": {
                "url": "https://github.com/rushdino/rushdino/pull/474", "number": 474,
                "title": "Reconnect SSE from the last cursor", "stage": "merged",
                "author": "rushdino-dev", "yours": true, "base": "dev", "head": "fix/sse-cursor"
            }
        }
    })
}

/// The task's pull requests on a server not signed in to GitHub.
fn setup_board_pr_signed_out(state: &mut AppState) {
    setup_board_task(state);
    state.board_pulls = serde_json::from_value(json!({
        "signedOut": true,
        "error": "Not signed in to GitHub on the server's machine. Sign in to GitHub from the task, or run `gh auth login` there.",
    }))
    .expect("valid signed-out fixture");
    github_sign_in_snapshot::set(Some("AB12-CD34".to_owned()));
}

/// The task with PR #482 open, its review dialog seeded with what GitHub answered.
fn setup_board_pr(state: &mut AppState) {
    setup_board_task(state);
    pull_request_snapshot::set(Some(pull_482()));
}

/// The same pull request opened by someone else, approved and ready to merge.
fn setup_board_pr_ready(state: &mut AppState) {
    setup_board_task(state);
    let mut pr = pull_482();
    pr["mergeableState"] = json!("clean");
    pr["canReview"] = json!(true);
    pr["status"]["yours"] = json!(false);
    pr["status"]["author"] = json!("linh-nguyen");
    pr["status"]["checks"] = json!("passing");
    pr["status"]["review"] = json!("approved");
    pr["status"]["merge"] = json!("ready");
    pr["checkRuns"][0]["state"] = json!("passing");
    pr["reviews"] = json!([
        {"author": "reviewer", "state": "approved", "body": "", "at": "2026-11-30T10:02:00Z"}
    ]);
    pull_request_snapshot::set(Some(pr));
}

/// What GitHub answers for PR #482 in the board fixture.
fn pull_482() -> serde_json::Value {
    let status = board_pulls()["pulls"]["https://github.com/rushdino/rushdino/pull/482"].clone();
    json!({
        "url": "https://github.com/rushdino/rushdino/pull/482", "number": 482,
        "title": "Guard uploads and IME Enter in the composer",
        "state": "open", "base": "dev", "head": "fix/ime-enter", "sha": "9f3c2a17b84e5d06c1a2f3e4d5c6b7a8091a2b3c",
        "merged": false, "draft": false, "mergeable": true, "mergeableState": "blocked",
        "status": status, "viewer": "rushdino-dev", "canReview": false,
        "body": "<!-- template -->\nThe send button stays disabled while files upload, and **⌘↵** no longer sends twice while the IME is composing.\n\n- Disable Send during upload\n- Ignore Enter while composing",
        "additions": 86, "deletions": 14, "changedFiles": 3,
        "files": [
            {"path": "crates/desktop/src/views/composer/mod.rs", "additions": 54, "deletions": 9, "change": "modified"},
            {"path": "crates/desktop/src/views/composer/upload.rs", "additions": 21, "deletions": 5, "change": "modified"},
            {"path": "crates/desktop/tests/composer_ime.rs", "additions": 11, "deletions": 0, "change": "added"}
        ],
        "checkRuns": [
            {"name": "check / desktop", "state": "failing", "url": "https://github.com/rushdino/rushdino/actions/runs/1"},
            {"name": "check / server", "state": "passing", "url": null},
            {"name": "check / scripts", "state": "passing", "url": null}
        ],
        "reviews": [],
        "comments": [
            {"author": "reviewer", "body": "Patched upload guard and IME Enter handling. Please take a final look before merge.", "at": "2026-11-30T09:10:00Z"}
        ]
    })
}

fn setup_board_collapsed(state: &mut AppState) {
    setup_board(state);
    state.sidebar.toggle(None);
}

fn setup_board_collapsed_task(state: &mut AppState) {
    setup_board_collapsed(state);
    state.board_task_id = Some("r1".to_owned());
}

fn setup_board_task(state: &mut AppState) {
    setup_board(state);
    state.board_task_notes.insert(
        "r1".to_owned(),
        vec![
            rushdino_desktop::models::BotTaskNote {
                id: "n-sys".to_owned(),
                task_id: "r1".to_owned(),
                author: "system".to_owned(),
                body: "Dispatched to Reviewer.".to_owned(),
                created_at: "2026-11-30T08:15:00Z".to_owned(),
                kind: "system_event".to_owned(),
                ..Default::default()
            },
            rushdino_desktop::models::BotTaskNote {
                id: "n-rev".to_owned(),
                task_id: "r1".to_owned(),
                author: "reviewer".to_owned(),
                body: "Patched upload guard and IME Enter handling on PR #482. @you please take a final look before merge.".to_owned(),
                created_at: "2026-11-30T09:10:00Z".to_owned(),
                kind: "comment".to_owned(),
                mentions: vec!["operator".to_owned()],
                ..Default::default()
            },
        ],
    );
    state.board_task_id = Some("r1".to_owned());
}

fn setup_board_done(state: &mut AppState) {
    setup_board(state);
    state.board_task_id = Some("d1".to_owned());
}

fn setup_board_wait(state: &mut AppState) {
    setup_board(state);
    let task = state.bot_tasks.iter_mut().find(|t| t.id == "k1").unwrap();
    task.status = "needs_you".into();
    task.wait = Some(rushdino_desktop::models::BotTaskWait {
        state: "overdue".into(),
        reason: "Confirm the lock order before the migration dry run.".into(),
        waiting_for: "operator".into(),
        due_at: Some("2026-11-30T09:00:00Z".into()),
        ..Default::default()
    });
    state.board_task_id = Some(task.id.clone());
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
    state.work_error =
        Some("error sending request for url (http://127.0.0.1:4100/api/tasks)".to_owned());
}

const PERSONAL_ID: &str = rushdino_desktop::models::spaces::FolderSpace::PERSONAL_ID;
fn personal_tree(
    mut tree: rushdino_desktop::models::spaces::SpaceTree,
) -> rushdino_desktop::models::spaces::SpaceTree {
    use rushdino_desktop::models::spaces::{FileKind, TreeEntry};
    for entry in &mut tree.entries {
        entry.local_available = true;
    }
    tree.entries.push(TreeEntry {
        path: String::new(),
        kind: FileKind::Folder,
        local_available: true,
        ..Default::default()
    });
    tree
}

fn setup_spaces(state: &mut AppState) {
    use rushdino_desktop::models::spaces::{Load, SpacePresence, SpaceTree};
    state.active_section = NavSection::Spaces;
    state.spaces.list = vec![rushdino_desktop::models::spaces::FolderSpace {
        id: PERSONAL_ID.into(),
        name: "My Space".into(),
        managed: true,
        ..Default::default()
    }];
    state.spaces.loaded = true;
    let tree: SpaceTree = serde_json::from_value(json!({
        "entries": [
            { "path": "design", "kind": "folder", "childCount": 2 },
            { "path": "design/App.canvas", "kind": "canvas", "modifiedAt": "2026-12-06T08:40:00Z", "lastEditor": "Designer" },
            { "path": "design/Onboarding.canvas", "kind": "canvas", "modifiedAt": "2026-12-05T16:00:00Z" },
            { "path": "music", "kind": "folder", "childCount": 1 },
            { "path": "music/Launch theme.song", "kind": "song", "modifiedAt": "2026-12-06T07:10:00Z", "lastEditor": "Songwriter" },
            { "path": "notes", "kind": "folder", "childCount": 1 },
            { "path": "notes/Release plan.md", "kind": "doc", "size": 4200, "modifiedAt": "2026-12-04T10:00:00Z" },
            { "path": "README.md", "kind": "doc", "size": 2100, "modifiedAt": "2026-12-02T10:00:00Z" },
            { "path": "logo.png", "kind": "image", "size": 48000, "modifiedAt": "2026-11-30T10:00:00Z" }
        ],
        "truncated": false
    }))
    .expect("valid tree");
    state
        .spaces
        .trees
        .insert(PERSONAL_ID.to_owned(), Load::Ready(personal_tree(tree)));
    let presence: Vec<SpacePresence> = serde_json::from_value(json!([
        { "botId": "architect", "botName": "Architect", "path": "design/App.canvas", "state": "running" }
    ]))
    .expect("valid presence");
    state
        .spaces
        .presence
        .insert(PERSONAL_ID.to_owned(), presence);
}

/// The personal folder is known; its files are on their way.
fn setup_spaces_folder_loading(state: &mut AppState) {
    use rushdino_desktop::models::spaces::Load;

    setup_spaces(state);
    state
        .spaces
        .trees
        .insert(PERSONAL_ID.to_owned(), Load::Loading);
}

fn setup_spaces_missing_folder(state: &mut AppState) {
    use rushdino_desktop::models::spaces::{Load, TreeError};

    setup_spaces(state);
    state.spaces.trees.insert(
        PERSONAL_ID.to_owned(),
        Load::Failed(TreeError::FolderMissing),
    );
}

/// The Space list still on its way.
fn setup_spaces_loading(state: &mut AppState) {
    state.active_section = NavSection::Spaces;
    state.spaces = Default::default();
}

fn setup_spaces_empty(state: &mut AppState) {
    state.active_section = NavSection::Spaces;
    state.spaces = Default::default();
    state.spaces.loaded = true;
}

fn setup_spaces_empty_folder(state: &mut AppState) {
    use rushdino_desktop::models::spaces::{Load, SpaceTree};
    setup_spaces(state);
    state.spaces.trees.insert(
        PERSONAL_ID.into(),
        Load::Ready(personal_tree(SpaceTree::default())),
    );
    state.spaces.presence.clear();
}

fn setup_settings_server(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Server;
}

fn setup_settings_app(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::App;
    // The desktop check is in flight, as it is on first opening.
    state.updates.desktop_checking = true;
}

fn setup_hosted_server(state: &mut AppState) {
    setup_settings_computers(state);
    state.active_settings_section = SettingsSectionKind::Server;
    state.saved_servers = SavedServers::default();
    state.local_data_folder = Some(PathBuf::from("/Users/operator/.rushdino"));
    if let Some(health) = state.health.as_mut() {
        health.chat_ready = Some(false);
        health.provider = Some("unavailable".into());
        health.runtime_unavailable_error = Some("provider error: Connect your ChatGPT or Claude subscription in Settings → Providers to enable chat on this server.".into());
        state.server_status = ServerStatus::Ready(health.clone());
    }
}

fn setup_hosted_providers(state: &mut AppState) {
    setup_hosted_server(state);
    state.subscriptions.clear();
    state.active_settings_section = SettingsSectionKind::Providers;
    // The server's machine has only Codex, signed in.
    let clis = clis_not_installed()
        .into_iter()
        .map(|mut cli| {
            if cli.id == "antigravity" {
                cli.installed = false;
                cli.path = None;
                cli.version = None;
                cli.auth_state = "not_installed".to_owned();
                cli.install_command =
                    Some("curl -fsSL https://antigravity.google/cli/install.sh | bash".to_owned());
            }
            cli
        })
        .collect();
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis)),
        ..Default::default()
    }));
}

fn move_servers(state: &mut AppState) -> Vec<TransferServer> {
    setup_settings_server(state);
    state.local_binary_available = true;
    state.saved_servers = SavedServers {
        local_home_id: None,
        active_profile_id: Some("local".to_owned()),
        profiles: vec![
            ServerProfile {
                id: "local".to_owned(),
                name: "This computer".to_owned(),
                kind: ServerKind::Local,
                api_url: None,
                last_connected_at: None,
                cert_sha256: None,
            },
            ServerProfile {
                id: "remote-1".to_owned(),
                name: "Railway Studio".to_owned(),
                kind: ServerKind::Remote,
                api_url: Some("https://rushdino.example.com".to_owned()),
                last_connected_at: None,
                cert_sha256: None,
            },
        ],
    };
    state.transfer_servers()
}

fn move_fixture(state: &mut AppState, hand_over: bool, merge: bool, shown: MoveDataShown) {
    let servers = move_servers(state);
    settings_snapshot::set(Some(SettingsFixture {
        move_data: Some(MoveDataFixture {
            servers,
            hand_over,
            merge,
            shown,
            background: false,
        }),
        ..Default::default()
    }));
}

fn export_fixture(state: &mut AppState, shown: ExportChatsShown) {
    setup_settings_server(state);
    settings_snapshot::set(Some(SettingsFixture {
        export_chats: Some(shown),
        ..Default::default()
    }));
}

fn setup_export_chats(state: &mut AppState) {
    export_fixture(
        state,
        ExportChatsShown::Choosing {
            bot: None,
            error: None,
        },
    );
}

fn setup_export_chats_bot(state: &mut AppState) {
    export_fixture(
        state,
        ExportChatsShown::Choosing {
            bot: Some("linh-nguyen".into()),
            error: Some("Server unreachable. Check that it is running, then try again.".into()),
        },
    );
}

fn setup_export_chats_saving(state: &mut AppState) {
    export_fixture(state, ExportChatsShown::Saving(18_874_368));
}

fn setup_export_chats_saved(state: &mut AppState) {
    export_fixture(
        state,
        ExportChatsShown::Saved {
            chats: 214,
            file: Some("rushdino-chats-2026-12-20.jsonl".into()),
        },
    );
}

fn setup_export_chats_none(state: &mut AppState) {
    export_fixture(
        state,
        ExportChatsShown::Saved {
            chats: 0,
            file: None,
        },
    );
}

fn setup_settings_move_data(state: &mut AppState) {
    move_fixture(state, true, false, MoveDataShown::Choosing);
}

fn setup_settings_move_data_merge(state: &mut AppState) {
    move_fixture(state, true, true, MoveDataShown::Choosing);
}

fn setup_settings_move_data_running(state: &mut AppState) {
    move_fixture(
        state,
        true,
        false,
        MoveDataShown::Running(Progress {
            step: Step::Sending,
            done: 312 * 1024 * 1024,
            total: 820 * 1024 * 1024,
        }),
    );
}

fn setup_settings_move_data_summary(state: &mut AppState) {
    move_fixture(state, false, true, MoveDataShown::Done(MoveReport {
        manifest: Manifest::default(),
        bytes: 163_264_000,
        notes: vec![
            "Added 316 other records.".into(),
            "Kept this server's version of what both had (the same id or the same content): 7 bots, 30 chats and 1,868 messages.".into(),
            "Kept this server's copy of 29 files both had.".into(),
            "Filled in settings this server lacked: profiles example.".into(),
            "Filled in secrets this server lacked: example_key.".into(),
        ],
        cli_notes: vec!["Not installed on Railway Studio — codex and opencode.".into()],
    }));
}

fn setup_move_notice(state: &mut AppState) {
    setup_settings_move_data_summary(state);
    settings_snapshot::background_move();
}

fn setup_move_notice_failed(state: &mut AppState) {
    setup_settings_move_data_failed(state);
    settings_snapshot::background_move();
}

fn setup_settings_move_data_done(state: &mut AppState) {
    move_fixture(
        state,
        false,
        false,
        MoveDataShown::Done(MoveReport {
            manifest: Manifest {
                counts: [
                    ("bots".to_owned(), 6),
                    ("conversations".to_owned(), 214),
                    ("memory".to_owned(), 3_812),
                    ("spaces".to_owned(), 9),
                    ("routines".to_owned(), 4),
                ]
                .into(),
                ..Manifest::default()
            },
            bytes: 820 * 1024 * 1024,
            notes: vec![
                "Space \"rush_dino\" is now at /data/home/rush_dino.".to_owned(),
                "Telegram connections and routines start turned off here, because the source \
                 keeps running; turn them on once the source no longer runs them."
                    .to_owned(),
            ],
            cli_notes: vec!["Not signed in on Railway Studio — codex and claude.".to_owned()],
        }),
    );
}

fn setup_settings_move_data_failed(state: &mut AppState) {
    move_fixture(
        state,
        true,
        false,
        MoveDataShown::Failed(MoveFailure {
            message: "Railway Studio runs an older RushDino than This computer (v0.2.0, This \
                      computer runs v0.2.1). Update Railway Studio, then try again."
                .to_owned(),
            resumed: Some(true),
        }),
    );
}

fn setup_settings_move_data_merge_done(state: &mut AppState) {
    move_fixture(
        state,
        true,
        true,
        MoveDataShown::Done(MoveReport {
            manifest: Manifest::default(),
            bytes: 820 * 1024 * 1024,
            notes: vec![
                "Added 2 bots, 37 chats, 4,210 messages, 812 Memory records, 3 Spaces and 1 \
                 routine."
                    .to_owned(),
                "Kept this server's version of what both had (the same id or the same \
                 content): 4 bots, 12 chats and 96 Memory records."
                    .to_owned(),
                "Added 214 files and kept this server's copy of 18 files both had.".to_owned(),
                "Filled in settings this server lacked: agent.default_model and profiles \
                 \"openrouter\"."
                    .to_owned(),
            ],
            cli_notes: Vec::new(),
        }),
    );
}

fn setup_settings_server_moved(state: &mut AppState) {
    move_servers(state);
    state.hand_over = Some(HandOver {
        state: HandOverState::Moved,
        since: "2026-12-10T08:00:00Z".to_owned(),
        target: Some("Railway Studio".to_owned()),
    });
}

fn cli_providers_fixture() -> Vec<CliProviderStatus> {
    let model = |id: &str| CliModelEntry {
        id: id.to_owned(),
        label: None,
    };
    let mut clis = vec![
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
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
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
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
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
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
            note: None,
            models: (0..20)
                .map(|i| model(&format!("gemini-model-{i}")))
                .collect(),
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
            install_command: None,
            install_guide: None,
            sign_in_from_app: false,
            note: None,
            models: Vec::new(),
            observed_at: "2026-12-03T06:00:00Z".to_owned(),
        },
    ];
    for cli in &mut clis {
        cli.install_guide = Some(
            match cli.id.as_str() {
                "codex" => "https://developers.openai.com/codex/cli",
                "claude" => "https://code.claude.com/docs/en/setup",
                "antigravity" => "https://antigravity.google/docs/cli/install",
                _ => "https://opencode.ai/v2/docs",
            }
            .to_owned(),
        );
    }
    clis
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

/// Two independent subscriptions and a server CLI. The second subscription is active.
fn setup_settings_providers_accounts(state: &mut AppState) {
    setup_settings_providers(state);
    state.subscriptions[0].profile_name = "Work".into();
    let mut personal = state.subscriptions[0].clone();
    personal.profile_id = "personal".into();
    personal.profile_name = "Personal".into();
    personal.plan_type = Some("plus".into());
    personal.credits = None;
    personal.windows[0].used_percent = 27.0;
    state.subscriptions.insert(0, personal);
}

fn setup_settings_add_account(state: &mut AppState) {
    setup_settings_providers_accounts(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        add_subscription: Some(("openai", "Research")),
        ..Default::default()
    }));
}

/// The Bot Info panel's Telegram and "Create a routine" buttons (right-anchored).
const TELEGRAM_CONNECT: ClickAt = |w, _| (w - 50.0, 628.0);
const NEW_GROUP: ClickAt = |_, _| (274., 243.);
/// The + beside "Bots" in the app sidebar.
const NEW_BOT: ClickAt = |_, _| (274.0, 279.0);
const CREATE_ROUTINE: ClickAt = |w, _| (w - 40.0, 460.0);

fn setup_telegram_disconnected(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": false, "state": "disconnected",
        "paired": false, "tokenConfigured": false,
    })));
}

fn setup_telegram_disabled(state: &mut AppState) {
    state.telegram_status.insert(
        "main".to_owned(),
        BotTelegramStatus {
            state: "disconnected".to_owned(),
            bot_username: Some("rushdino_dino_bot".to_owned()),
        },
    );
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": false, "state": "disconnected",
        "botUsername": "rushdino_dino_bot", "paired": true,
        "allowedUsername": "operator", "tokenConfigured": true,
    })));
}

fn setup_telegram_pairing(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": false, "state": "pairing",
        "botUsername": "rushdino_dino_bot", "paired": false,
        "pairingCode": "K7Q2MX", "tokenConfigured": true,
    })));
}

// Direct actions in the 440 px centered dialog.
const TELEGRAM_REPLACE: ClickAt = |w, h| (w / 2.0 + 188.0, h / 2.0 - 26.0);
const TELEGRAM_DISCONNECT: ClickAt = |w, h| (w / 2.0 + 75.0, h / 2.0 + 62.0);
const TELEGRAM_DISCONNECT_CANCEL: ClickAt = |w, h| (w / 2.0 + 62.0, h / 2.0 + 40.0);
const TELEGRAM_CANCEL: ClickAt = |w, h| (w / 2.0 + 80.0, h / 2.0 + 59.0);

fn setup_telegram_pairing_expired(_: &mut AppState) {
    telegram_snapshot::set(Some(json!({
        "botId": "main", "connected": false, "state": "pairing",
        "botUsername": "rushdino_dino_bot", "paired": false,
        "tokenConfigured": true,
    })));
}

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
/// edge once the panel stacks under the chat (less than 760 px beside the sidebar and the 280 px
/// list); the state select sits at its end.
fn channel_header_end(w: f32) -> f32 {
    if w - side_width(w) - 280.0 < 760.0 {
        w - 20.0
    } else {
        w - 300.0 - 20.0
    }
}
const CHANNEL_STATE_MENU: ClickAt = |w, _| (channel_header_end(w) - 45.0, 32.0);
const CHANNEL_STATE_BLOCKED: ClickAt = |w, _| (channel_header_end(w) - 55.0, 146.0);
/// The first list row of the list column, under its 46 px header and the 28 px "To Review" label.
const CHANNEL_FIRST_ROW: ClickAt = |w, _| (side_width(w) + 140.0, 100.0);
/// The "My Space" crumb at the left of an open Space's trail, and the overview's search field.
const SPACES_CRUMB_HOME: ClickAt = |w, _| (side_width(w) + 56.0, 23.0);
const SPACES_OVERVIEW_SEARCH: ClickAt = |w, _| (w - 245.0, 23.0);
/// The task row under "Started from this chat", right under the summary in the active chat.
const CHANNEL_FIRST_TASK: ClickAt = |w, _| (520.0 + shift(w), 308.0);

/// `hh:mm` today (or `days_ago` days before) in the local zone, as the server's UTC stamp, so
/// the page shows the same times on every run.
fn channel_stamp(days_ago: i64, hour: u32, minute: u32) -> String {
    (chrono::Local::now().date_naive() - chrono::Duration::days(days_ago))
        .and_hms_opt(hour, minute, 0)
        .and_then(|at| at.and_local_timezone(chrono::Local).single())
        .expect("the time exists locally")
        .with_timezone(&chrono::Utc)
        .to_rfc3339()
}

fn channels_fixture() -> serde_json::Value {
    let seat = |id: &str, name: &str, role: &str, user: Option<&str>| json!({ "botId": id, "botName": name, "role": role, "accountUsername": user });
    let channel = |id: &str,
                   kind: &str,
                   title: &str,
                   state: &str,
                   notes: &str,
                   headline: &str,
                   held: u64,
                   seats: serde_json::Value| {
        json!({
            "id": id, "platform": "telegram", "externalChatId": "-100", "externalThreadId": "",
            "kind": kind, "title": title, "state": state, "notes": notes,
            "conversationId": format!("channel-{id}"), "createdAt": "2026-11-30T08:00:00Z",
            "updatedAt": "2026-11-30T09:00:00Z", "messageCount": 4, "seats": seats,
            "headline": headline,
            "heldCount": held,
        })
    };
    let item = |id: &str, kind: &str, bot: (&str, &str), text: &str, at: String| {
        json!({ "id": id, "kind": kind, "text": text, "writtenBy": bot.0, "writtenByName": bot.1,
                "sourceMessageId": null, "updatedAt": at })
    };
    let work = |id: &str,
                kind: &str,
                title: &str,
                bot: Option<(&str, &str)>,
                status: &str,
                task: Option<&str>| {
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
            channel("c2", "group", "Hanoi resellers", "pending", "", "", 4, json!([
                seat("main", "Dino", "lead", Some("rushdino_dino_bot")),
            ])),
            channel("c1", "group", "Acme VIP customers", "active",
                "Reply in English and keep it short. Never quote prices; pricing questions go to Minh.",
                "Chasing when order A-1042 ships",
                0, json!([
                    seat("main", "Dino", "lead", Some("rushdino_dino_bot")),
                    seat("builder", "Builder", "observer", Some("rushdino_builder_bot")),
                ])),
            channel("c3", "dm", "Linh Tran", "active", "", "Wants the November invoice resent", 0, json!([
                seat("main", "Dino", "lead", Some("rushdino_dino_bot")),
            ])),
            channel("c4", "group", "Weekend volunteers with a really long group title", "paused", "",
                "Planning Saturday’s beach cleanup", 0, json!([
                    seat("linh-nguyen", "Linh Nguyễn", "lead", None),
                ])),
            channel("c5", "topic", "", "blocked", "", "", 0, json!([])),
        ],
        "memory": {
            "channelId": "c1", "headline": "Chasing when order A-1042 ships", "itemsLeft": 23,
            "items": [
                item("m1", "about", dino, "Acme’s VIP buyers are chasing order A-1042; Ana Pereira needs it before Friday.", channel_stamp(2, 10, 15)),
                item("m2", "about", dino, "Minh is Acme’s staff contact and answers anything about pricing.", channel_stamp(2, 10, 20)),
                item("m3", "decided", dino, "The warehouse ships A-1042 on Thursday; Ana has been told.", channel_stamp(0, 18, 40)),
                item("m4", "open", dino, "Ana asked for 10% off her next order; waiting for Kien.", channel_stamp(0, 18, 50)),
                item("m5", "instruction", dino, "Send tracking links only after the warehouse confirms pickup.", channel_stamp(1, 9, 5)),
                item("m6", "lesson", dino, "Give a ship date with the day the warehouse confirmed it, so the customer knows how fresh it is.", channel_stamp(1, 20, 5)),
                item("m7", "lesson", dino, "Check the order number against the warehouse sheet before answering a delivery question.", channel_stamp(3, 9, 30)),
            ],
        },
        "tasks": [
            work("task:t1", "task", "Confirm the A-1042 ship date with the warehouse", Some(builder), "in_progress", Some("t1")),
            work("input:req-1", "question", "Ana asks for 10% off her next order", Some(dino), "needs_you", None),
            work("task:t2", "task", "Resend the November invoice", None, "todo", Some("t2")),
        ],
        "people": [
            person("777", "Kien", None, "operator"),
            person("42", "Ana Pereira", Some("ana"), "customer"),
            person("51", "Minh", Some("minh"), "staff"),
        ],
        "messages": [
            { "id": "m1", "direction": "in", "senderUserId": "42", "senderName": "Thao Nguyen", "senderRole": "customer",
              "text": "Hi! We resell in Hanoi and want to stock your tea.\nWho do we talk to about wholesale prices?", "state": "held", "createdAt": "2026-12-04T09:10:00Z" },
            // Thao's second message joins the first under one name.
            { "id": "m1b", "direction": "in", "senderUserId": "42", "senderName": "Thao Nguyen", "senderRole": "customer",
              "text": "Our shop is on Hang Bac street.", "state": "held", "createdAt": "2026-12-04T09:10:30Z" },
            { "id": "m2", "direction": "in", "senderUserId": "77", "senderName": "Spam bot", "text": "buy now", "state": "skipped", "createdAt": "2026-12-04T09:11:00Z" },
            { "id": "m3", "direction": "in", "senderUserId": "43", "senderName": "Bao", "senderRole": "customer",
              "text": "We need 200 boxes before Tet.", "state": "held", "createdAt": "2026-12-04T09:12:00Z" },
            { "id": "m4", "direction": "in", "senderUserId": "44", "senderName": "", "senderRole": "customer",
              "text": "<b>not bold</b> **not bold either**", "state": "held", "createdAt": "2026-12-04T09:14:00Z" },
        ],
    })
}

/// A group's chat while its bots work.
fn setup_groups(state: &mut AppState) {
    state.active_section = NavSection::Groups;
    groups_snapshot::set(Some(team::page(false)));
}

fn setup_groups_details(state: &mut AppState) {
    state.active_section = NavSection::Groups;
    groups_snapshot::set(Some(team::page(true)));
}

/// The pending chat (first in the list): its held messages, nothing done yet.
fn setup_channels(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["memory"] = json!({ "items": [] });
    fixture["tasks"] = json!([]);
    fixture["people"] = json!([
        { "platform": "telegram", "platformUserId": "42", "displayName": "Thao Nguyen", "username": null,
          "role": "customer", "isOperator": false, "messageCount": 1, "lastMessageAt": null },
        { "platform": "telegram", "platformUserId": "43", "displayName": "Bao", "username": null,
          "role": "customer", "isOperator": false, "messageCount": 1, "lastMessageAt": null },
    ]);
    channels_snapshot::set(Some(fixture));
}

/// The active group with every section: what the bots remember, started work and rules.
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

/// An active DM where the bots remember nothing yet and nothing has happened.
fn setup_channels_empty_sections(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["picked"] = json!("c3");
    fixture["memory"] = json!({ "items": [] });
    fixture["tasks"] = json!([]);
    fixture["people"] = json!([]);
    channels_snapshot::set(Some(fixture));
}

/// Each review section failed on its own; the page and the rules still work.
fn setup_channels_section_errors(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    let mut fixture = channels_fixture();
    fixture["picked"] = json!("c1");
    fixture["memoryError"] = json!("Server returned HTTP 502");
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

/// The list's first load, before the server answers.
fn setup_channels_loading(state: &mut AppState) {
    state.active_section = NavSection::Channels;
    channels_snapshot::set(Some(json!({ "loading": true })));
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

fn setup_routines_form_invalid(_: &mut AppState) {
    let mut fixture = routines_fixture();
    fixture["form"] = json!("new");
    fixture["formError"] = json!("Name the routine.");
    fixture["history"] = serde_json::Value::Null;
    routines_snapshot::set(Some(fixture));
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

/// Editing a routine on a custom interval saved in UTC: the value sits beside the menu.
fn setup_routines_edit_custom(_: &mut AppState) {
    let mut fixture = routines_fixture();
    fixture["form"] = json!("loop-2");
    fixture["history"] = serde_json::Value::Null;
    routines_snapshot::set(Some(fixture));
}

fn setup_routines_empty(_: &mut AppState) {
    routines_snapshot::set(Some(json!({ "items": [] })));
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

const GMAIL_SCOPES: [&str; 4] = [
    "https://www.googleapis.com/auth/gmail.readonly",
    "https://www.googleapis.com/auth/gmail.compose",
    "https://www.googleapis.com/auth/gmail.modify",
    "https://www.googleapis.com/auth/gmail.settings.basic",
];
const RAILWAY_SCOPES: [&str; 4] = [
    "workspace:member",
    "support:read",
    "support:write",
    "offline_access",
];
const DRIVE_SCOPES: [&str; 2] = [
    "https://www.googleapis.com/auth/drive.readonly",
    "https://www.googleapis.com/auth/drive.file",
];

fn connectors_fixture() -> serde_json::Value {
    json!([
        { "name": "gmail", "url": "https://gmailmcp.googleapis.com/mcp/v1", "oauth": true, "signed_in": true,
          "scopes": GMAIL_SCOPES, "bots": ["writer"], "status": { "kind": "connected" }, "tool_count": 30 },
        { "name": "drive", "url": "https://drivemcp.googleapis.com/mcp/v1", "oauth": true, "signed_in": false,
          "scopes": DRIVE_SCOPES, "bots": [],
          "status": { "kind": "sign_in_required", "message": "Sign in to drive in Settings › Connectors." }, "tool_count": 0 },
        { "name": "github", "url": "https://api.githubcopilot.com/mcp/", "status": { "kind": "connected" }, "tool_count": 12 },
        { "name": "postgres", "url": "http://127.0.0.1:8931/mcp", "status": { "kind": "error", "message": "Server exited during start-up" }, "tool_count": 0 },
    ])
}

fn connector_presets_fixture() -> serde_json::Value {
    let setup = json!({
        "issuer": "https://accounts.google.com",
        "url": "https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true",
        "client_saved": true,
    });
    json!([
        { "id": "gmail", "label": "Gmail", "description": "Read, search, draft and label mail.", "name": "gmail",
          "url": "https://gmailmcp.googleapis.com/mcp/v1", "scopes": GMAIL_SCOPES, "client_setup": setup },
        { "id": "gmail_readonly", "label": "Gmail (read only)", "description": "Read and search mail, nothing else.",
          "name": "gmail", "url": "https://gmailmcp.googleapis.com/mcp/v1",
          "scopes": ["https://www.googleapis.com/auth/gmail.readonly"], "client_setup": setup },
        { "id": "drive", "label": "Google Drive", "description": "Read files; edit the ones it made.", "name": "drive",
          "url": "https://drivemcp.googleapis.com/mcp/v1", "scopes": DRIVE_SCOPES, "client_setup": setup },
        { "id": "github", "label": "GitHub", "description": "Work with repos, issues and PRs.",
          "name": "github", "url": "https://api.githubcopilot.com/mcp/", "scopes": [], "github_account": true },
        { "id": "github_readonly", "label": "GitHub (read only)",
          "description": "Read repos, issues and PRs; nothing can be changed.", "name": "github",
          "url": "https://api.githubcopilot.com/mcp/readonly", "scopes": [], "github_account": true },
        { "id": "railway", "label": "Railway", "description": "Deploy services; read their logs.",
          "name": "railway", "url": "https://mcp.railway.com", "scopes": RAILWAY_SCOPES },
        { "id": "vercel", "label": "Vercel", "description": "Manage deployments; read logs.",
          "name": "vercel", "url": "https://mcp.vercel.com", "scopes": ["openid", "offline_access"] },
        { "id": "supabase", "label": "Supabase", "description": "Manage projects and run SQL.",
          "name": "supabase", "url": "https://mcp.supabase.com/mcp", "scopes": [] },
        { "id": "supabase_readonly", "label": "Supabase (read only)",
          "description": "Read projects, tables and logs; nothing can be changed.", "name": "supabase",
          "url": "https://mcp.supabase.com/mcp?read_only=true", "scopes": ["projects:read", "database:read"] },
    ])
}

/// The next patch release after this app's own version.
fn next_app_version() -> semver::Version {
    let mut v = semver::Version::parse(rushdino_desktop::updates::app_version()).unwrap();
    v.patch += 1;
    v
}

/// Update state for the footer scenes: the server runs 0.1.3 (the base fixture), the app is
/// current and so is every release, unless a scene says otherwise.
fn updates_fixture(
    state: &mut AppState,
    managed: bool,
    staged: Option<&str>,
    app_update: bool,
    open: bool,
) {
    use rushdino_desktop::desktop_updates::DesktopRelease;
    let mut status = update_status_fixture();
    status.managed_service = managed;
    status.install_supported = managed;
    status.last_update = None;
    status.staged = staged.map(|version| rushdino_desktop::models::chat::StagedUpdateInfo {
        version: version.to_owned(),
        sha256: "00".repeat(32),
    });
    state.updates.server_status = Some(status);
    state.updates.desktop_release =
        app_update.then(|| DesktopRelease::fixture(&next_app_version().to_string()));
    state.updates.desktop_checked = true;
    state.updates.latest_server = Some(
        staged
            .and_then(|v| semver::Version::parse(v).ok())
            .unwrap_or_else(|| semver::Version::parse("0.1.3").unwrap()),
    );
    state.updates.open = open;
}

fn setup_updates_button(state: &mut AppState) {
    setup_home(state);
    updates_fixture(state, true, None, true, false);
}

fn setup_updates_two(state: &mut AppState) {
    setup_home(state);
    state.updates.server_host = Some(host_fixture("vps-1", None));
    updates_fixture(state, true, Some("0.1.4"), true, true);
}

fn setup_updates_app_bound(state: &mut AppState) {
    setup_home(state);
    updates_fixture(state, true, Some("0.1.4"), true, true);
    state.updates.placement_override =
        Some(rushdino_desktop::updates::decide::ServerPlacement::AppBound);
}

fn setup_updates_hosted(state: &mut AppState) {
    setup_home(state);
    state.updates.server_host = Some(host_fixture("web", Some("Railway")));
    updates_fixture(state, false, None, true, true);
    // The server's latest release is newer than what runs there.
    state.updates.latest_server = Some(semver::Version::parse("0.1.4").unwrap());
}

/// An app update while a Railway server with a deploy token already runs the latest release:
/// only the app row, no Update now for the server.
fn setup_updates_hosted_deploy(state: &mut AppState) {
    setup_home(state);
    state.updates.server_host = Some(host_fixture("web", Some("Railway")));
    updates_fixture(state, false, None, true, true);
    if let Some(status) = state.updates.server_status.as_mut() {
        status.hosted_update = Some(rushdino_desktop::models::chat::HostedUpdateInfo {
            deployment_id: "example-deployment".to_owned(),
            pending: false,
        });
    }
}

/// The same with a newer server release out: Update both.
fn setup_updates_hosted_deploy_new(state: &mut AppState) {
    setup_updates_hosted_deploy(state);
    state.updates.latest_server = Some(semver::Version::parse("0.1.4").unwrap());
}

/// Only the server has a newer release: Update server.
fn setup_updates_hosted_only(state: &mut AppState) {
    setup_updates_hosted_deploy_new(state);
    state.updates.desktop_release = None;
}

/// The server declined Update both because its bots are at work.
fn setup_updates_hosted_busy(state: &mut AppState) {
    setup_updates_hosted_deploy_new(state);
    state.updates.feedback = Some((
        "The server is busy. Try again when active work has finished.".to_owned(),
        true,
    ));
}

/// Check for Updates… with everything current on a Railway server with a deploy token.
fn setup_updates_uptodate_hosted(state: &mut AppState) {
    setup_updates_hosted_deploy(state);
    state.updates.desktop_release = None;
}

fn setup_updates_mismatch(state: &mut AppState) {
    use rushdino_desktop::client::backend::CompatIssue;
    setup_home(state);
    updates_fixture(state, true, None, true, true);
    state.server_status =
        ServerStatus::Error(CompatIssue::ServerNeedsNewerApp.message(false).to_owned());
}

/// A server from before this app's API level: the page in place of the app's pages, with the
/// one way to update a Railway server.
fn setup_updates_server_behind(state: &mut AppState) {
    setup_updates_hosted(state);
    state.updates.open = false;
    server_behind(state);
}

/// The same for a server the installer runs as a service, with an update already downloaded.
fn setup_updates_server_behind_managed(state: &mut AppState) {
    setup_home(state);
    state.updates.server_host = Some(host_fixture("vps-1", None));
    updates_fixture(state, true, Some("0.1.4"), false, false);
    server_behind(state);
}

/// After Update server: the page waits for the server to come back on the new version.
fn setup_updates_server_behind_updating(state: &mut AppState) {
    setup_updates_server_behind_managed(state);
    if let Some(status) = state.updates.server_status.as_mut() {
        status.apply_requested = true;
    }
}

fn server_behind(state: &mut AppState) {
    if let ServerStatus::Ready(health) = &mut state.server_status {
        health.api_level = None;
        state.health = Some(health.clone());
    }
}

fn setup_updates_installing(state: &mut AppState) {
    setup_home(state);
    updates_fixture(state, true, Some("0.1.4"), false, true);
    if let Some(status) = state.updates.server_status.as_mut() {
        status.apply_requested = true;
    }
}

fn setup_updates_failed(state: &mut AppState) {
    setup_home(state);
    updates_fixture(state, true, Some("0.1.4"), false, true);
    if let Some(status) = state.updates.server_status.as_mut() {
        status.failure = Some(rushdino_desktop::models::chat::UpdateFailureReceipt {
            version: "0.1.4".to_owned(),
            message: "The downloaded server did not pass its checksum.".to_owned(),
            at: "2026-12-13T10:00:00Z".to_owned(),
        });
    }
}

/// After Check for Updates… with nothing new: the quiet "up to date" note.
fn setup_updates_uptodate(state: &mut AppState) {
    setup_home(state);
    updates_fixture(state, true, None, false, true);
}

fn host_fixture(name: &str, platform: Option<&str>) -> rushdino_desktop::models::chat::ServerHost {
    rushdino_desktop::models::chat::ServerHost {
        name: name.to_owned(),
        os: "linux".to_owned(),
        arch: "x86_64".to_owned(),
        version: "0.1.3".to_owned(),
        platform: platform.map(str::to_owned),
    }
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

fn setup_settings_server_update_ready(state: &mut AppState) {
    // Two servers, so the Connection menu offers Move data.
    move_servers(state);
    state.hand_over = None;
    settings_snapshot::set(Some(SettingsFixture {
        update_status: Some(update_status_fixture()),
        ..Default::default()
    }));
}

fn setup_settings_server_hosted_update(state: &mut AppState) {
    setup_settings_server_update_ready(state);
    if let Some(server) = state.active_server.as_mut() {
        server.name = "Hosted server".to_owned();
        server.kind = ServerKind::Remote;
    }
    state.api = Some(Arc::new(
        rushdino_desktop::client::ApiClient::new("http://127.0.0.1:9", &"00".repeat(32))
            .expect("fixture credential"),
    ));
    let mut status = update_status_fixture();
    status.managed_service = false;
    status.install_supported = false;
    status.staged = None;
    status.hosted_update = Some(rushdino_desktop::models::chat::HostedUpdateInfo {
        deployment_id: "example-deployment".to_owned(),
        pending: false,
    });
    settings_snapshot::set(Some(SettingsFixture {
        update_status: Some(status),
        ..Default::default()
    }));
}

/// A server that staged 0.1.4 (Check for updates on a server that is no service) while that
/// release is out: `install_supported` says whether a release can replace its program.
fn setup_settings_server_update_unmanaged(
    state: &mut AppState,
    platform: Option<&str>,
    install_supported: bool,
) {
    setup_settings_server_update_ready(state);
    state.updates.server_host = Some(host_fixture("web", platform));
    state.updates.latest_server = Some(semver::Version::new(0, 1, 4));
    let mut status = update_status_fixture();
    status.managed_service = false;
    status.install_supported = install_supported;
    settings_snapshot::set(Some(SettingsFixture {
        update_status: Some(status),
        ..Default::default()
    }));
}

/// Railway without a deploy token: the image tag to deploy.
fn setup_settings_server_update_railway(state: &mut AppState) {
    setup_settings_server_update_unmanaged(state, Some("Railway"), true);
}

/// Railway after it deployed 0.1.4: the release the server had downloaded is no update.
fn setup_settings_server_update_railway_done(state: &mut AppState) {
    setup_settings_server_update_railway(state);
    let mut status = update_status_fixture();
    status.managed_service = false;
    status.current_version = "0.1.4".to_owned();
    settings_snapshot::set(Some(SettingsFixture {
        update_status: Some(status),
        ..Default::default()
    }));
}

/// Railway with a deploy token and a newer release: Update now.
fn setup_settings_server_update_hosted_deploy(state: &mut AppState) {
    setup_settings_server_hosted_update(state);
    state.updates.server_host = Some(host_fixture("web", Some("Railway")));
    state.updates.latest_server = Some(semver::Version::new(0, 1, 4));
}

/// A release in ~/.local/bin run by hand, not as a service: the command to run.
fn setup_settings_server_update_by_hand(state: &mut AppState) {
    setup_settings_server_update_unmanaged(state, None, true);
}

/// A build from source: the news and why no button.
fn setup_settings_server_update_source(state: &mut AppState) {
    setup_settings_server_update_unmanaged(state, None, false);
}

/// The server inside the app: Update app.
fn setup_settings_server_update_app_bound(state: &mut AppState) {
    use rushdino_desktop::desktop_updates::DesktopRelease;
    setup_settings_server_update_unmanaged(state, None, false);
    state.updates.desktop_release = Some(DesktopRelease::fixture(&next_app_version().to_string()));
    state.updates.desktop_checked = true;
    state.updates.placement_override =
        Some(rushdino_desktop::updates::decide::ServerPlacement::AppBound);
}

fn setup_settings_server_cant_connect(state: &mut AppState) {
    setup_settings_server(state);
    state.server_status = ServerStatus::Error("connection refused".to_owned());
}

// The server row's ⋯ and the Version row's: 24 px buttons aligned to the right edge of the
// 640 px page column.
const SERVER_ROW_MORE: ClickAt = |w, _| (page_x0(w) + (w - page_x0(w) + 640.0) / 2.0 - 12.0, 141.0);
const SERVER_VERSION_MORE: ClickAt =
    |w, _| (page_x0(w) + (w - page_x0(w) + 640.0) / 2.0 - 12.0, 206.0);
/// Settings › Providers with Claude's row opened to its session and weekly windows.
fn setup_settings_providers_expanded(state: &mut AppState) {
    setup_settings_providers(state);
    state.hand_over = None;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        expanded_accounts: vec!["claude-max".to_owned()],
        ..Default::default()
    }));
}

/// Settings › Providers with OpenRouter's + chosen: sign in, or paste a key.
fn setup_settings_providers_add_openrouter(state: &mut AppState) {
    setup_settings_providers(state);
    state.hand_over = None;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        connector_panel: Some(ConnectorPanel::Key("openrouter_api_key")),
        ..Default::default()
    }));
}

/// Settings › Providers with an OpenRouter key saved, its field open to replace it.
fn setup_settings_providers_keys(state: &mut AppState) {
    setup_settings_providers(state);
    state.hand_over = None;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        profiles: Some(vec![ProviderProfileSummary {
            id: "openrouter-key".to_owned(),
            name: "OpenRouter".to_owned(),
            provider_kind: "openrouter".to_owned(),
            auth_method: Some("apikey".to_owned()),
            base_url: None,
            default_model: String::new(),
        }]),
        credentials: Some(json!({ "profiles": { "openrouter-key": { "api_key": "***" } } })),
        connector_panel: Some(ConnectorPanel::Key("openrouter_api_key")),
        ..Default::default()
    }));
}

/// Settings › Providers with the web search key saved: a Services group, and image generation and
/// memory review offered under Add.
fn setup_settings_providers_services(state: &mut AppState) {
    setup_settings_providers(state);
    state.hand_over = None;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        credentials: Some(json!({ "tinyfish_api_key": "***" })),
        ..Default::default()
    }));
}

/// The + on Image generation: its key dialog.
fn setup_settings_providers_add_service(state: &mut AppState) {
    setup_settings_providers(state);
    state.hand_over = None;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        credentials: Some(json!({ "tinyfish_api_key": "***" })),
        connector_panel: Some(ConnectorPanel::Key("gemini_api_key")),
        ..Default::default()
    }));
}

/// Settings › Providers on this computer with no subscription: only the CLIs' own readings.
fn setup_settings_providers_local_sign_in(state: &mut AppState) {
    setup_settings_providers(state);
    state.hand_over = None;
    state
        .subscriptions
        .retain(|sub| sub.profile_id.starts_with("cli:"));
}

/// Settings › Providers on this computer, ChatGPT's sign-in waiting in the browser.
/// No subscription, and the CLI check still running.
fn setup_settings_providers_loading(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Providers;
    settings_snapshot::set(Some(SettingsFixture::default()));
}

/// The CLI check failed on the server.
fn setup_settings_providers_error(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Providers;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Err("Server returned HTTP 502".to_owned())),
        ..Default::default()
    }));
}

/// The CLI fixture with Claude Code and OpenCode not installed yet.
fn clis_not_installed() -> Vec<CliProviderStatus> {
    cli_providers_fixture()
        .into_iter()
        .map(|mut cli| {
            let script = match cli.id.as_str() {
                "claude" => Some("curl -fsSL https://claude.ai/install.sh | bash"),
                "opencode" => Some("curl -fsSL https://opencode.ai/v2/install | bash"),
                _ => None,
            };
            if let Some(script) = script {
                cli.installed = false;
                cli.path = None;
                cli.version = None;
                cli.account = None;
                cli.plan = None;
                cli.auth_state = "not_installed".to_owned();
                cli.install_command = Some(script.to_owned());
            }
            cli
        })
        .collect()
}

fn setup_settings_providers_not_installed(state: &mut AppState) {
    setup_settings_providers(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_not_installed())),
        ..Default::default()
    }));
}

fn setup_settings_providers_install_confirm(state: &mut AppState) {
    setup_settings_providers(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_not_installed())),
        cli_dialog: Some(("claude", true)),
        ..Default::default()
    }));
}

/// Codex and Claude Code signed out; the server runs their sign-ins itself.
fn clis_signed_out() -> Vec<CliProviderStatus> {
    cli_providers_fixture()
        .into_iter()
        .map(|mut cli| {
            if matches!(cli.id.as_str(), "codex" | "claude") {
                cli.auth_state = "needs_login".to_owned();
                cli.account = None;
                cli.plan = None;
                cli.sign_in_from_app = true;
                cli.install_guide = Some(
                    if cli.id == "codex" {
                        "https://developers.openai.com/codex/cli"
                    } else {
                        "https://code.claude.com/docs/en/setup"
                    }
                    .to_owned(),
                );
            }
            cli
        })
        .collect()
}

fn cli_sign_in_session(cli: &str) -> CliSignInSession {
    CliSignInSession {
        id: format!("{cli}-sign-in"),
        cli: cli.to_owned(),
        state: "waiting".to_owned(),
        url: None,
        code: None,
        asks_for_code: false,
        message: None,
    }
}

/// Sign in to Claude Code, before it starts: what it does, and the command to run by hand.
fn setup_settings_providers_cli_app_sign_in(state: &mut AppState) {
    setup_settings_providers(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_signed_out())),
        cli_dialog: Some(("claude", false)),
        ..Default::default()
    }));
}

/// Codex's sign-in waiting: the page to open and the code to type there.
fn setup_settings_providers_cli_device_code(state: &mut AppState) {
    setup_settings_providers(state);
    let mut session = cli_sign_in_session("codex");
    session.url = Some("https://auth.openai.com/codex/device".to_owned());
    session.code = Some("WXYZ-1234".to_owned());
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_signed_out())),
        cli_dialog: Some(("codex", false)),
        cli_sign_in: Some(session),
        ..Default::default()
    }));
}

/// Claude Code's sign-in waiting for the code its page gives back.
fn setup_settings_providers_cli_paste_code(state: &mut AppState) {
    setup_settings_providers(state);
    let mut session = cli_sign_in_session("claude");
    session.url = Some("https://claude.ai/oauth/authorize?code=true".to_owned());
    session.asks_for_code = true;
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_signed_out())),
        cli_dialog: Some(("claude", false)),
        cli_sign_in: Some(session),
        ..Default::default()
    }));
}

fn setup_settings_providers_cli_sign_in(state: &mut AppState) {
    setup_settings_providers(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        cli_dialog: Some(("opencode", false)),
        ..Default::default()
    }));
}

fn setup_settings_providers_installing(state: &mut AppState) {
    setup_settings_providers(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_not_installed())),
        cli_install: Some(("claude", "running", "Running the installer")),
        ..Default::default()
    }));
}

/// Antigravity's installer has put `agy` in place but is still running: a look at the CLIs
/// already reads it as signed out, and the row keeps saying Installing until the installer ends.
fn setup_settings_providers_installing_found(state: &mut AppState) {
    setup_settings_providers(state);
    state
        .subscriptions
        .retain(|sub| sub.provider != "antigravity");
    let clis = cli_providers_fixture()
        .into_iter()
        .map(|mut cli| {
            if cli.id == "antigravity" {
                cli.auth_state = "needs_login".to_owned();
                cli.install_command =
                    Some("curl -fsSL https://antigravity.google/cli/install.sh | bash".to_owned());
            }
            cli
        })
        .collect();
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis)),
        cli_install: Some(("antigravity", "running", "Running the installer")),
        ..Default::default()
    }));
}

fn setup_settings_providers_install_failed(state: &mut AppState) {
    setup_settings_providers(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(clis_not_installed())),
        cli_install: Some((
            "opencode",
            "failed",
            "The installer stopped: curl: (6) Could not resolve host: opencode.ai",
        )),
        ..Default::default()
    }));
}

fn setup_settings_providers_signing_in(state: &mut AppState) {
    setup_settings_providers_local_sign_in(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        subscription_sign_in: Some(("ChatGPT", true)),
        ..Default::default()
    }));
}

fn setup_settings_providers_claude_paste(state: &mut AppState) {
    setup_settings_providers_local_sign_in(state);
    settings_snapshot::set(Some(SettingsFixture {
        cli_providers: Some(Ok(cli_providers_fixture())),
        subscription_sign_in: Some(("Claude", false)),
        ..Default::default()
    }));
}

/// Settings › Providers on a server elsewhere, signed in to ChatGPT; Claude lost its sign-in.
fn setup_hosted_providers_signed_in(state: &mut AppState) {
    setup_hosted_providers(state);
    for (provider, name, status) in [
        ("openai", "ChatGPT", "available"),
        ("anthropic", "Claude", "disconnected"),
    ] {
        state.subscriptions.push(SubscriptionMetrics {
            profile_id: format!("{provider}-oauth"),
            profile_name: name.to_owned(),
            provider: provider.to_owned(),
            plan_type: None,
            status: status.to_owned(),
            observed_at: None,
            error: None,
            windows: Vec::new(),
            credits: None,
        });
    }
    if let Some(health) = state.health.as_mut() {
        health.chat_ready = Some(true);
        health.runtime_unavailable_error = None;
        state.server_status = ServerStatus::Ready(health.clone());
    }
}

fn setup_settings_server_devmode(state: &mut AppState) {
    setup_settings_server(state);
    state.developer_mode = true;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors_fixture())),
        update_status: Some(update_status_fixture()),
        ..Default::default()
    }));
}

fn setup_settings_server_devmode_end(state: &mut AppState) {
    setup_settings_server(state);
    state.developer_mode = true;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors_fixture())),
        update_status: Some(update_status_fixture()),
        scroll_to_bottom: true,
        ..Default::default()
    }));
}

fn sandbox_fixture(undoing: Option<&str>) -> SettingsFixture {
    let ago = |secs: i64| (chrono::Utc::now() - chrono::Duration::seconds(secs)).to_rfc3339();
    SettingsFixture {
        config: Some(settings_config_fixture()),
        checkpoints: Some(serde_json::json!({ "items": [
            { "id": "c1", "runId": "r1", "botId": "scout", "repo": "/Users/kien/code/rush_dino", "commitId": "a1", "createdAt": ago(4 * 60), "restoredAt": null },
            { "id": "c2", "runId": "r2", "botId": "builder", "repo": "/Users/kien/code/web-app", "commitId": "a2", "createdAt": ago(3 * 3_600), "restoredAt": null },
            { "id": "c3", "runId": "r3", "botId": "scout", "repo": "/Users/kien/code/rush_dino", "commitId": "a3", "createdAt": ago(86_400 * 2), "restoredAt": ago(86_400) }
        ]})),
        grants: Some(serde_json::json!({ "items": [
            { "botId": "scout", "kind": "host", "value": "api.openweathermap.org", "grantedBy": "reviewer", "reason": "The operator asked for tomorrow's forecast", "createdAt": ago(600) },
            { "botId": "builder", "kind": "path", "value": "/Users/kien/code/shared-ui", "grantedBy": "operator", "reason": "Update the shared button in the design kit", "createdAt": ago(7_200) },
            { "botId": "builder", "kind": "host", "value": "registry.example-cdn.net", "grantedBy": "learned", "reason": "reached while the egress proxy only recorded", "createdAt": ago(86_400 * 3) }
        ]})),
        checkpoint_undoing: undoing.map(str::to_owned),
        ..Default::default()
    }
}

/// Settings › Sandbox: runs that can be undone, one undone, and what bots were allowed.
fn setup_settings_sandbox(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Sandbox;
    settings_snapshot::set(Some(sandbox_fixture(None)));
}

/// Settings › Sandbox with an undo waiting to be confirmed.
fn setup_settings_sandbox_confirm(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Sandbox;
    settings_snapshot::set(Some(sandbox_fixture(Some("c1"))));
}

/// Settings › Sandbox before any bot changed a repository or was allowed more.
fn setup_settings_sandbox_empty(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Sandbox;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        checkpoints: Some(serde_json::json!({ "items": [] })),
        grants: Some(serde_json::json!({ "items": [] })),
        ..Default::default()
    }));
}

/// Settings › Server on a remote server: a pairing code waiting, this desktop, another one,
/// a revoked one and an address shut out for failed signatures.
fn setup_settings_computers(state: &mut AppState) {
    state.active_section = NavSection::Settings;
    state.active_settings_section = SettingsSectionKind::Server;
    state.active_server = Some(ActiveServerInfo {
        profile_id: Some("remote-1".to_owned()),
        name: "Railway Studio".to_owned(),
        kind: ServerKind::Remote,
        api_url: Some("https://rushdino.example.com".to_owned()),
        from_env: false,
    });
    let now = chrono::Utc::now().timestamp();
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        devices: Some(serde_json::json!({ "devices": [
            { "id": "dev_1", "name": "Kien's MacBook Pro", "publicKey": "k1", "createdAt": now - 86_400 * 9, "lastSeenAt": now - 20, "revokedAt": null, "current": true },
            { "id": "dev_2", "name": "Office iMac", "publicKey": "k2", "createdAt": now - 86_400 * 4, "lastSeenAt": now - 3 * 3_600, "revokedAt": null, "current": false },
            { "id": "dev_3", "name": "Old ThinkPad", "publicKey": "k3", "createdAt": now - 86_400 * 30, "lastSeenAt": now - 86_400 * 12, "revokedAt": now - 86_400 * 2, "current": false }
        ], "blockedAddresses": [
            { "address": "198.51.100.23", "retryAfterSecs": 720 }
        ]})),
        pair_requests: Some(serde_json::json!({ "requests": [
            { "requestId": "r1", "code": "K7M-9P2", "deviceName": "Windows desktop", "expiresInSecs": 270 }
        ]})),
        ..Default::default()
    }));
}

fn setup_settings_computers_code(state: &mut AppState) {
    setup_settings_computers(state);
    let code = ConnectCode {
        url: state
            .active_server
            .as_ref()
            .and_then(|server| server.api_url.clone()),
        token: "k3j4h5g6f7d8s9a0q1w2e3r4t5".to_owned(),
        cert_sha256: None,
    };
    settings_snapshot::set(Some(SettingsFixture {
        devices: Some(serde_json::json!({ "devices": [] })),
        connect_code: Some(code.encode()),
        ..Default::default()
    }));
}

/// Settings › Connectors: Gmail signed in, Drive waiting for a sign-in and GitHub working. The
/// fixture's hand-written server (postgres) shows on MCP servers instead.
fn setup_settings_connectors(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors_fixture())),
        connector_presets: Some(connector_presets_fixture()),
        ..Default::default()
    }));
}

/// No connector yet: Gmail, Google Drive, GitHub, Railway, Vercel and Supabase offered, each
/// with a +.
fn setup_settings_connectors_empty(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(json!([]))),
        connector_presets: Some(connector_presets_fixture()),
        ..Default::default()
    }));
}

/// A dozen connectors, Railway and Supabase (read only) among them; the hand-written ones show
/// on MCP servers, so Connectors keeps its ready-made ones.
fn setup_settings_connectors_many(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    let mut list = connectors_fixture();
    let more = json!([
        { "name": "linear", "url": "https://mcp.linear.app/mcp", "oauth": true, "signed_in": true,
          "status": { "kind": "connected" }, "tool_count": 23 },
        { "name": "notion", "url": "https://mcp.notion.com/mcp", "oauth": true, "signed_in": true,
          "status": { "kind": "connected" }, "tool_count": 15 },
        { "name": "sentry", "url": "https://mcp.sentry.dev/mcp", "oauth": true, "signed_in": false,
          "status": { "kind": "sign_in_required", "message": "Sign in to sentry in Settings › Connectors." }, "tool_count": 0 },
        { "name": "wiki", "url": "https://wiki.example.com/mcp", "status": { "kind": "connecting" }, "tool_count": 0 },
        { "name": "calendar", "url": "http://127.0.0.1:8932/mcp", "status": { "kind": "connected" }, "tool_count": 7 },
        { "name": "figma", "url": "http://127.0.0.1:3845/mcp", "status": { "kind": "connected" }, "tool_count": 9 },
        { "name": "railway", "url": "https://mcp.railway.com", "oauth": true, "signed_in": true,
          "scopes": RAILWAY_SCOPES, "status": { "kind": "connected" }, "tool_count": 41 },
        { "name": "supabase", "url": "https://mcp.supabase.com/mcp?read_only=true", "oauth": true, "signed_in": true,
          "scopes": ["projects:read", "database:read"], "status": { "kind": "connected" }, "tool_count": 18 },
    ]);
    if let (Some(list), Some(more)) = (list.as_array_mut(), more.as_array()) {
        list.extend(more.iter().cloned());
    }
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(list)),
        connector_presets: Some(connector_presets_fixture()),
        ..Default::default()
    }));
}

/// Remove on Gmail's menu: the confirmation under Your connectors.
fn setup_settings_connectors_remove_gmail(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors_fixture())),
        connector_presets: Some(connector_presets_fixture()),
        connector_removing: Some("gmail".to_owned()),
        ..Default::default()
    }));
}

/// The + on Gmail: full access or read only.
fn setup_settings_connectors_add_gmail(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(json!([]))),
        connector_presets: Some(connector_presets_fixture()),
        connector_panel: Some(ConnectorPanel::Package("gmail".to_owned())),
        ..Default::default()
    }));
}

/// The + on GitHub: full access or read only.
fn setup_settings_connectors_add_github(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(json!([]))),
        connector_presets: Some(connector_presets_fixture()),
        connector_panel: Some(ConnectorPanel::Package("github".to_owned())),
        ..Default::default()
    }));
}

/// GitHub added on a machine not signed in to GitHub: Sign in opens GitHub's one-time code.
fn setup_settings_connectors_github_signed_out(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(json!([
            { "name": "github", "url": "https://api.githubcopilot.com/mcp/", "github_account": true,
              "status": { "kind": "sign_in_required", "message": "sign in to GitHub on the server's machine to use it" },
              "tool_count": 0 },
        ]))),
        connector_presets: Some(connector_presets_fixture()),
        ..Default::default()
    }));
    github_sign_in_snapshot::set(Some("AB12-CD34".to_owned()));
}

/// The + on Supabase: full access or read only.
fn setup_settings_connectors_add_supabase(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(json!([]))),
        connector_presets: Some(connector_presets_fixture()),
        connector_panel: Some(ConnectorPanel::Package("supabase".to_owned())),
        ..Default::default()
    }));
}

/// The servers added by address on their own page: one working with a key, one on this computer
/// still connecting, one waiting for a sign-in, one with changed tools and one that failed.
/// Gmail and Drive stay on Connectors.
fn mcp_servers_fixture() -> serde_json::Value {
    let mut list = connectors_fixture();
    let more = json!([
        { "name": "wiki", "url": "https://wiki.example.com/mcp", "header": true,
          "status": { "kind": "connected" }, "tool_count": 6 },
        { "name": "figma", "url": "http://127.0.0.1:3845/mcp", "status": { "kind": "connecting" }, "tool_count": 0 },
        { "name": "notes", "url": "https://notes.example.com/mcp", "oauth": true, "signed_in": false,
          "status": { "kind": "sign_in_required", "message": "Sign in to notes in Settings › Connectors › MCP servers." }, "tool_count": 0 },
        { "name": "tracker", "url": "https://mcp.tracker.example.com/v1", "oauth": true, "signed_in": true,
          "status": { "kind": "connected" }, "tool_count": 23, "tools_changed": ["create_issue"] },
    ]);
    if let (Some(list), Some(more)) = (list.as_array_mut(), more.as_array()) {
        list.extend(more.iter().cloned());
    }
    list
}

fn mcp_servers_scene(
    state: &mut AppState,
    connectors: serde_json::Value,
    fixture: SettingsFixture,
) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::McpServers;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Ok(connectors)),
        connector_presets: Some(connector_presets_fixture()),
        ..fixture
    }));
}

fn setup_settings_mcp_servers(state: &mut AppState) {
    mcp_servers_scene(state, mcp_servers_fixture(), SettingsFixture::default());
}

/// A long server list exposes the search field below the tabs.
fn setup_settings_mcp_servers_many(state: &mut AppState) {
    let mut list = mcp_servers_fixture();
    if let Some(items) = list.as_array_mut() {
        for (idx, name) in ["docs", "crm", "billing", "metrics", "search", "calendar"]
            .into_iter()
            .enumerate()
        {
            items.push(
                json!({ "name": name, "url": format!("https://{name}.example.com/mcp"),
                "status": { "kind": "connected" }, "tool_count": 2 + idx }),
            );
        }
    }
    mcp_servers_scene(state, list, SettingsFixture::default());
}

/// Add a server: its name, address and how it signs in.
fn setup_settings_mcp_servers_add(state: &mut AppState) {
    mcp_servers_scene(
        state,
        mcp_servers_fixture(),
        SettingsFixture {
            connector_panel: Some(ConnectorPanel::Custom),
            ..Default::default()
        },
    );
}

/// Add a server that takes an API key.
fn setup_settings_mcp_servers_add_key(state: &mut AppState) {
    mcp_servers_scene(
        state,
        mcp_servers_fixture(),
        SettingsFixture {
            connector_panel: Some(ConnectorPanel::Custom),
            server_auth: Some(ServerAuth::Key),
            ..Default::default()
        },
    );
}

/// Edit… on wiki, which has a key saved: its address, a field to replace the key, Remove key.
fn setup_settings_mcp_servers_edit(state: &mut AppState) {
    mcp_servers_scene(
        state,
        mcp_servers_fixture(),
        SettingsFixture {
            connector_panel: Some(ConnectorPanel::Edit("wiki".to_owned())),
            ..Default::default()
        },
    );
}

/// Remove server on postgres: the confirmation under the list.
fn setup_settings_mcp_servers_remove(state: &mut AppState) {
    mcp_servers_scene(
        state,
        mcp_servers_fixture(),
        SettingsFixture {
            connector_removing: Some("postgres".to_owned()),
            ..Default::default()
        },
    );
}

/// The connector list not answered yet.
fn setup_settings_connectors_loading(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connector_presets: Some(connector_presets_fixture()),
        ..Default::default()
    }));
}

fn setup_settings_mcp_servers_loading(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::McpServers;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connector_presets: Some(connector_presets_fixture()),
        ..Default::default()
    }));
}

fn setup_settings_connectors_error(state: &mut AppState) {
    setup_settings_server(state);
    state.active_settings_section = SettingsSectionKind::Connectors;
    settings_snapshot::set(Some(SettingsFixture {
        config: Some(settings_config_fixture()),
        connectors: Some(Err("Server returned HTTP 502".to_owned())),
        ..Default::default()
    }));
}

// Gmail's overflow button sits at the right edge of the full-width content row.
const CONNECTORS_GMAIL_MORE: ClickAt =
    |w, _| (page_x0(w) + (w - page_x0(w) + 640.0) / 2.0 - 28.0, 191.0);

// 30d segment: 57 px left of the 688 px page column's right padding edge.
const METRICS_RANGE_30D: ClickAt = |w, _| {
    (
        page_x0(w) + (w - page_x0(w) + 688.0) / 2.0 - 24.0 - 57.0,
        67.0,
    )
};

fn metrics_fixture() -> serde_json::Value {
    let days = [
        "2026-11-24",
        "2026-11-25",
        "2026-11-26",
        "2026-11-27",
        "2026-11-28",
        "2026-11-29",
        "2026-11-30",
    ];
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
        "bots": [
            { "agentId": "builder", "totalTokens": 1_800_000, "turns": 30, "costUsd": 19.02 },
            { "agentId": "main", "totalTokens": 3_200_000, "turns": 50, "costUsd": 18.70 },
            { "agentId": "architect", "totalTokens": 880_000, "turns": 16, "costUsd": 9.50 },
            { "agentId": "linh-nguyen", "totalTokens": 342_000, "turns": 12, "costUsd": 2.20 }
        ],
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
    state.active_settings_section = SettingsSectionKind::Usage;
    settings_snapshot::usage::set(Some(fixture));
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
    let days = [
        "2026-11-24",
        "2026-11-25",
        "2026-11-26",
        "2026-11-27",
        "2026-11-28",
        "2026-11-29",
        "2026-11-30",
    ];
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
    let tool = |name: &str, calls: i64, failed: i64, p95: Option<f64>| {
        json!({ "name": name, "calls": calls,
        "succeeded": calls - failed, "failed": failed, "blocked": 0, "running": 0, "timedCalls": calls,
        "p95DurationMs": p95, "totalDurationMs": p95.map(|p| p * calls as f64 * 0.4),
        "quality": days.iter().skip(2).enumerate().map(|(i, d)| json!({ "bucket": d, "judged": 10 + i,
            "irrelevant": i % 3, "argumentMismatch": (i + 1) % 2, "unhelpful": i % 4 })).collect::<Vec<_>>() })
    };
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
    metrics_tab(
        state,
        "Tools",
        json!({ "tool": "web_fetch", "tabError": "Server returned HTTP 502" }),
    );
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
    metrics_tab(
        state,
        "Cache",
        json!({ "cache": {
        "conversations": [{ "id": "c1", "title": "Refactor the billing worker" }, { "id": "c2", "title": "" }],
        "selectedConversationId": "c1", "points": points,
        "summary": { "calls": 40, "reportedCalls": 36, "cacheReadTokens": 1_020_000, "hitRate": 0.71 }
    } }),
    );
}

fn breakdown_group(key: &str, calls: i64, scale: f64) -> serde_json::Value {
    json!({ "key": key, "figures": { "calls": calls, "meanPromptBreakdown": {
        "l1Static": 2_400.0, "l2Slow": 1_100.0 * scale, "l3Fast": 300.0, "toolDefinitions": 5_200.0,
        "history": 9_000.0 * scale, "ephemeralContext": 600.0, "toolResults": 4_100.0 * scale, "unattributed": 120.0 } } })
}

fn setup_metrics_breakdown(state: &mut AppState) {
    let groups: Vec<serde_json::Value> = [
        "2026-11-25",
        "2026-11-26",
        "2026-11-27",
        "2026-11-28",
        "2026-11-29",
        "2026-11-30",
    ]
    .iter()
    .enumerate()
    .map(|(i, d)| breakdown_group(d, 20 + i as i64 * 12, 0.6 + i as f64 * 0.2))
    .collect();
    metrics_tab(
        state,
        "Breakdown",
        json!({ "breakdown": { "groups": groups } }),
    );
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
    metrics_tab(
        state,
        "Compare",
        json!({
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
        }),
    );
}

fn setup_metrics_compare_prompt(state: &mut AppState) {
    metrics_tab(
        state,
        "Compare",
        json!({ "catalog": [["gpt-6.2-sol"], [], ["chat"]] }),
    );
}

fn setup_metrics_bottlenecks(state: &mut AppState) {
    let trace = dev_trace();
    let trace_id = trace["traceId"].clone();
    dev_snapshot::set(Some(json!({ "trace": trace })));
    metrics_tab(
        state,
        "Bottlenecks",
        json!({ "bottlenecks": {
        "promptParts": [
            { "part": "toolResults", "tokens": 1_820_000, "share": 0.31, "within": "history", "traceIds": [trace_id] },
            { "part": "toolDefinitions", "tokens": 1_100_000, "share": 0.19 }
        ],
        "tools": [{ "name": "bash", "calls": 620, "resultTokens": 910_000, "meanResultTokens": 1_468, "carriedTokens": 2_400_000, "traceIds": ["t3"] }],
        "skills": { "note": "Index cost is per call; body cost is when a skill is opened.", "items": [] },
        "cacheBreaks": [{ "conversationId": "conversation-0123456789", "botId": "main", "breaks": 3, "cacheWriteTokensAfter": 54_000 }],
        "loops": [{ "traceId": "t1", "conversationId": "conversation-9876543210", "botId": "research", "llmCalls": 42, "toolCalls": 41, "totalTokens": 1_300_000 }]
    } }),
    );
}

fn setup_metrics_bottlenecks_error(state: &mut AppState) {
    metrics_tab(
        state,
        "Bottlenecks",
        json!({ "tabError": "Server returned HTTP 500" }),
    );
}

fn setup_usage_dreaming(state: &mut AppState) {
    state.developer_mode = false;
    setup_metrics_with(
        state,
        json!({
            "overview": metrics_fixture(), "showDream": true, "expandedProposal":"proposal-applied",
            "proposalDetail": {
              "proposal":{"id":"proposal-applied","kind":"skill","subject":"File reading","status":"applied","createdAt":"2026-11-30T18:05:00Z","reason":"Checks passed","costUsd":0.041,"tokens":12500,"observedTasks":10,"savingsUsd":0.14},
              "before":"Read the file before editing.","after":"Reuse a recent read if the file is unchanged.","diff":null,"evidenceIds":["e1","e2"],"redacted":false,
              "events":[{"status":"tested","reason":"Both checks passed","createdAt":"2026-11-30T18:04:00Z","dreamId":"cycle","data":{"cases":[{"id":"case-1","baseline":{"status":"fail","reason":"Repeated the read"},"candidate":{"status":"pass","reason":"Reused the read"}}]}},
                {"status":"applied","reason":"Checks passed","createdAt":"2026-11-30T18:05:00Z","dreamId":"cycle","data":{}}]
            },
            "dreaming":{
              "summary":{"cycles":2,"tokens":43920,"costUsd":0.118,"improved":1,"measuring":0,"reopened":0},
              "learning":{"confirmed":1,"estimatedSavingsUsd":0.14,"netSavingsUsd":0.022,"calibration":"Limited evidence"},
              "proposals":[{"id":"proposal-applied","kind":"skill","subject":"File reading","status":"applied","createdAt":"2026-11-30T18:05:00Z","reason":"Checks passed","costUsd":0.041,"tokens":12500,"observedTasks":10,"savingsUsd":0.14},
                {"id":"proposal-rejected","kind":"skill","subject":"Search shortcuts","status":"rejected","createdAt":"2026-11-29T18:05:00Z","reason":"A safety check failed","costUsd":0.02,"tokens":4500,"observedTasks":0,"savingsUsd":null}],
              "issues":[{"id":"review","agentId":"main","detector":"repeated_read","priority":1,"status":"improved",
                "tasks":8,"occurrences":23,"finding":"The same file was read several times before an edit.",
                "action":"Check the previous read before opening an unchanged file again.",
                "traceIds":["task-1","task-2"],"checks":["inspect_trace","compare_outcomes"],"costUsd":0.041,
                "before":{"tasks":10,"tokens":12500,"costUsd":0.042,"correctionRate":null,"signalRate":0.6,"durationMs":39700},
                "after":{"tasks":10,"tokens":8500,"costUsd":0.028,"correctionRate":null,"signalRate":0.2,"durationMs":25600},
                "savingsUsd":0.014,"breakEvenTasks":3}],
              "runs":[{"id":"cycle","startedAt":"2026-11-30T18:05:00Z","durationMs":23100,"status":"completed","tokens":21400,
                "traceId":"trace","costUsd":0.056,"stages":[{"stage":"investigate","model":"gpt-6.2-sol","calls":3,
                "issueId":"review","tokens":12500,"promptTokens":9000,"cacheReadTokens":4500,"cacheWriteTokens":null,"costUsd":0.041},
                {"stage":"gather","model":"gpt-6.2-sol","calls":2,"tokens":8900,"promptTokens":7800,
                "cacheReadTokens":2100,"cacheWriteTokens":null,"costUsd":0.015}]},
                {"id":"earlier","startedAt":"2026-11-29T18:00:00Z","status":"completed","tokens":22520,
                  "traceId":"earlier","costUsd":0.062,"stages":[]}],
              "detectors":[{"detector":"repeated_read","reviewed":5,"dismissed":2}]
            }
        }),
    );
}

fn setup_usage_tasks(state: &mut AppState) {
    dev_snapshot::set(Some(json!({ "trace": dev_trace() })));
    state.developer_mode = false;
    setup_metrics_with(
        state,
        json!({
            "overview": metrics_fixture(), "taskBot": "main", "expandedTrace": "request-a",
            "tasks": [
                {"title": "Review the weekly sales report", "startedAt": "2026-11-30T06:20:00Z",
                 "durationMs": 84000, "status": "completed", "totalTokens": 39450, "costUsd": 0.19,
                 "traces": [{"title": "Review the weekly sales report", "traceId": "request-a",
                             "channel": {"platform": "telegram", "title": "Sales team", "outcome": "replied"}},
                            {"title": "Include a regional breakdown", "traceId": "request-b"}]},
                {"title": "Can we ship the release today?", "channel": {"platform": "telegram", "title": "Release team", "outcome": "reacted"}, "startedAt": "2026-11-30T04:02:00Z",
                 "durationMs": 9100, "status": "failed", "totalTokens": 5400, "costUsd": null,
                 "traces": [{"title": "Can we ship the release today?", "traceId": "request-c", "channel": {"platform": "telegram", "title": "Release team", "outcome": "reacted"}}]},
                {"title": "[Started by agent channel:legacy-id, not the user] instructions", "startedAt": "2026-11-29T00:10:00Z",
                 "durationMs": 24600, "status": "completed", "totalTokens": 27800, "costUsd": 0.12,
                 "traces": [{"title": "[Started by agent channel:legacy-id, not the user] instructions", "traceId": "request-d"}]}
            ]
        }),
    );
}

/// A tab chosen earlier, then Developer mode turned off: Overview, no tab bar.
fn setup_metrics_devmode_off(state: &mut AppState) {
    metrics_tab(state, "Compare", json!({}));
    state.developer_mode = false;
}

fn brain_fixture() -> BrainData {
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
    let mut retired = record(
        "rec-old",
        "memory",
        "The web app uses npm.",
        1,
        "2026-11-13T09:00:00Z",
    );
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
        record(
            "rec-short",
            "memory",
            "You like short answers that keep technical terms as they are.",
            6,
            "2026-11-25T09:00:00Z",
        ),
        in_project(record(
            "rec-branch",
            "memory",
            "Branches are `<type>/<topic>`, branched from `dev`; PRs target `dev`.",
            2,
            "2026-11-20T09:00:00Z",
        )),
        in_project(record(
            "rec-schema",
            "memory",
            "Schema changes go in new migrations only, such as `crates/common/migrations/20261216000000_initial.sql`.",
            1,
            "2026-11-18T09:00:00Z",
        )),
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
        pin(
            "pin-push",
            "Ask before pushing, opening a PR or writing to the issue tracker.",
            true,
        ),
        pin(
            "pin-keychain",
            "Never touch ~/.rushdino or the Keychain without asking.",
            true,
        ),
    ];
    let change = |id: &str,
                  actor: &str,
                  kind: &str,
                  action: &str,
                  op: &str,
                  record: Option<&str>,
                  text: &str,
                  at: &str,
                  undoable: bool| BrainChange {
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
    let mut pin_add = change(
        "pin-push",
        "main",
        "pin",
        "added",
        "pin_add",
        None,
        "Ask before pushing, opening a PR or writing to the issue tracker.",
        "2026-11-30T09:42:00Z",
        false,
    );
    pin_add.pin_id = Some("pin-push".to_owned());
    let mut merged = change(
        "chg-merge",
        "dreamer",
        "memory",
        "edited",
        "merge",
        Some("rec-bun"),
        "The web app uses `bun`, not npm; tests run with `bun run --cwd web test`.",
        &merged_today,
        true,
    );
    merged.previous_text = Some("The web app uses npm.".to_owned());
    merged.reason = Some("Merged with an older npm memory.".to_owned());
    let mut undone = change(
        "chg-retire",
        "dreamer",
        "memory",
        "retired",
        "retire",
        Some("rec-old"),
        "The web app uses npm.",
        "2026-11-29T22:00:00Z",
        false,
    );
    undone.undone_at = Some("2026-11-30T08:00:00Z".to_owned());
    let changes = vec![
        pin_add,
        merged,
        undone,
        change(
            "chg-guid",
            "dreamer",
            "guidance",
            "added",
            "add",
            Some("rec-guidance"),
            "When a test fails, say so with the output before anything else.",
            "2026-11-27T09:00:00Z",
            true,
        ),
        change(
            "chg-short",
            "main",
            "memory",
            "added",
            "add",
            Some("rec-short"),
            "You like short answers that keep technical terms as they are.",
            "2026-11-25T09:00:00Z",
            true,
        ),
        change(
            "chg-bun",
            "dreamer",
            "memory",
            "added",
            "add",
            Some("rec-bun"),
            "The web app uses bun.",
            "2026-11-12T09:00:00Z",
            false,
        ),
    ];
    let skill = |name: &str, description: &str, built_in: bool, used_by: &[&str]| SkillRecord {
        name: name.to_owned(),
        description: description.to_owned(),
        instructions: format!(
            "# {name}\n\n{description}.\n\n1. Read the request.\n2. Do the work.\n3. Report what changed."
        ),
        path: format!("~/.rushdino/skills/{name}/SKILL.md"),
        tools: vec!["read".to_owned(), "shell".to_owned()],
        is_built_in: built_in,
        enabled: true,
        used_by: used_by
            .iter()
            .map(|n| SkillUser {
                id: n.to_lowercase(),
                name: (*n).to_owned(),
            })
            .collect(),
    };
    let mut data = BrainData::default();
    data.records = BrainLoad::Ready(records);
    data.pins = BrainLoad::Ready(pins);
    data.changes = BrainLoad::Ready(changes);
    data.skills = BrainLoad::Ready(vec![
        skill(
            "handoff",
            "Hands a task to another bot with its context",
            true,
            &["Ankylo"],
        ),
        skill(
            "release-notes",
            "Writes release notes from merged pull requests",
            false,
            &[],
        ),
        skill(
            "code-review",
            "Reviews a branch against the coding standards",
            false,
            &["Ankylo", "Triceratops"],
        ),
    ]);
    data
}

fn setup_brain(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    state.brain = brain_fixture();
}

fn setup_brain_collapsed(state: &mut AppState) {
    setup_brain(state);
    state.sidebar.toggle(None);
}

fn setup_brain_undo_failed(state: &mut AppState) {
    setup_brain(state);
    state.brain.undo.insert(
        "chg-guid".to_owned(),
        UndoState::Failed("Can't undo this: the record changed since".to_owned()),
    );
}

/// Memory loaded with nothing in it yet.
fn setup_brain_empty(state: &mut AppState) {
    state.active_section = NavSection::Brain;
    let mut data = brain_fixture();
    data.records = BrainLoad::Ready(Vec::new());
    data.pins = BrainLoad::Ready(Vec::new());
    data.changes = BrainLoad::Ready(Vec::new());
    state.brain = data;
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
        candidate: "# code-review\n\nReviews a branch against standards and verifies tests pass."
            .to_owned(),
        diff: "- 2. Do the work.\n+ 2. Run cargo clippy and targeted tests before approving."
            .to_owned(),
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
        summary: "Set busy_timeout >= 5000ms and serialize write transactions through one pool."
            .to_owned(),
        sources: vec![ResearchSource {
            title: "SQLite PRAGMA busy_timeout docs".to_owned(),
            url: "https://sqlite.org/pragma.html#pragma_busy_timeout".to_owned(),
            snippet: "Sets a sleep handler when another connection holds the write lock."
                .to_owned(),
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
    // Learning is a Developer mode tab.
    state.developer_mode = true;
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
        rich_content: None,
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
    connect_snapshot::set_error(None);
    telegram_snapshot::set(None);
    routines_snapshot::set(None);
    channels_snapshot::set(None);
    groups_snapshot::set(None);
    settings_snapshot::usage::set(None);
    dev_snapshot::set(None);
    pull_request_snapshot::set(None);
    github_sign_in_snapshot::set(None);
    state.show_server_connect = false;
    state.api = None;
    state.updates = Default::default();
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
    state.direct_bot_messages.clear();
    state.agents_loaded = true;
    state.messages_loaded = true;
    state.direct_messages_loaded_for = None;
    state.needs_you.clear();
    state.needs_you_open = false;
    state.feed_error = None;
    state.last_error = None;
    state.active_settings_section = SettingsSectionKind::Providers;
    let health = HealthResponse {
        status: "ok".to_owned(),
        version: Some("0.1.3".to_owned()),
        provider: Some("openai".to_owned()),
        chat_ready: Some(true),
        connection_required: Some(false),
        uptime_secs: Some(120),
        effective_profile_id: Some("codex-prolite".to_owned()),
        runtime_unavailable_error: None,
        service: Some("rushdino".to_owned()),
        server_name: Some("Studio Mac".to_owned()),
        api_version: Some(2),
        min_client_api_version: Some(2),
        api_level: Some(rushdino_desktop::client::backend::DESKTOP_API_LEVEL),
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
            Some("gpt-6.2-sol"),
            Some("Default"),
        ),
        fixture_agent(
            "architect",
            "Architect",
            "The Web task remains blocked on schema sign-off.",
            Some("claude-opus-4-6"),
            Some("high"),
        ),
        fixture_agent(
            "builder",
            "Builder",
            "Acknowledged. The docs draft and crate checks are green.",
            Some("gpt-5.3-codex"),
            Some("medium"),
        ),
        fixture_agent(
            "build-lead",
            "Build Lead",
            "Coordinates implementation, review, and test sign-off.",
            None,
            None,
        ),
        fixture_agent(
            "linh-nguyen",
            "Linh Nguyễn",
            "Soạn và biên tập bản thảo bài viết sản phẩm.",
            None,
            None,
        ),
        fixture_agent(
            "reviewer",
            "Reviewer",
            "Changes requested before sign-off on migration lock.",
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
        epoch_id: None,
    });

    state.spaces = Default::default();

    let task =
        |id: &str, title: &str, status: &str, agent: Option<&str>, done_at: Option<&str>| BotTask {
            id: id.to_owned(),
            title: title.to_owned(),
            status: status.to_owned(),
            assigned_agent: agent.map(str::to_owned),
            updated_at: "2026-11-29T18:00:00Z".to_owned(),
            completed_at: done_at.map(str::to_owned),
            ..Default::default()
        };
    state.bot_tasks = vec![
        task(
            "t1",
            "Run web tests for PR #482",
            "in_progress",
            Some("builder"),
            None,
        ),
        task(
            "t2",
            "Draft release notes 0.9.2",
            "in_progress",
            Some("linh-nguyen"),
            None,
        ),
        task(
            "t3",
            "Fix SSE reconnect cursor",
            "completed",
            Some("builder"),
            Some("2026-11-29T17:40:00Z"),
        ),
        task(
            "t4",
            "Review PR #482",
            "completed",
            Some("reviewer"),
            Some("2026-11-29T17:20:00Z"),
        ),
        task(
            "t5",
            "Remove legacy icon rail",
            "completed",
            Some("architect"),
            Some("2026-11-29T16:00:00Z"),
        ),
        task(
            "t6",
            "Migrate bots to SQLite",
            "completed",
            Some("build-lead"),
            Some("2026-11-29T15:00:00Z"),
        ),
        task("t7", "Plan Q1 roadmap", "todo", Some("main"), None),
    ];
    state.work_loaded = true;
    state.work_error = None;
    state.board_task_id = None;
    state.sidebar = Default::default();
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
        reasoning_efforts: Some(
            ["low", "medium", "high", "xhigh", "max"]
                .map(str::to_owned)
                .to_vec(),
        ),
        ..AvailableModel::default()
    };
    state.provider_models.insert(
        "codex-prolite".to_owned(),
        vec![
            model("gpt-6.2-sol", "GPT-6.2 Sol"),
            model("gpt-6.2-astra", "GPT-6.2 Astra"),
        ],
    );
    state.provider_models.insert(
        "claude-max".to_owned(),
        vec![model("claude-opus-5-5", "Claude Opus 5.5")],
    );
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
    resolved_model: Option<&str>,
    effort: Option<&str>,
) -> AgentSummary {
    AgentSummary {
        id: id.to_owned(),
        slug: String::new(),
        is_main: false,
        name: name.to_owned(),
        emoji: String::new(),
        workspace: format!("/tmp/agents/{id}"),
        description: description.to_owned(),
        system_prompt: "Curious and direct. Explain tradeoffs clearly.".to_owned(),
        rules: None,
        inbox_enabled: true,
        data_capable: false,
        claim_tags: None,
        temperament: None,
        color: None,
        avatar: None,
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
        activity: None,
        current_step: None,
        pending_inbox_count: 0,
        pending_approval_count: 0,
        last_completed_at: None,
        last_outcome_at: None,
        last_direct_message: None,
    }
}

fn capture_gallery(
    cx: &mut VisualTestAppContext,
    pref: AppearancePreference,
    mode: &str,
    dir: &Path,
) -> Vec<String> {
    let mut files = Vec::new();
    cx.update(|app| theme::apply_appearance(pref, None, app));
    for (index, title) in gallery::PAGES.iter().enumerate() {
        let window: AnyWindowHandle = cx
            .open_offscreen_window(size(px(900.), px(720.)), |window, app| {
                let page = app.new(|cx| gallery::Gallery::new(index, window, cx));
                app.new(|cx| Root::new(page, window, cx))
            })
            .expect("open gallery")
            .into();
        let mut save = |cx: &mut VisualTestAppContext, suffix: &str| {
            settle(cx);
            let file = format!("gallery_{}{suffix}_{mode}.png", title.to_lowercase());
            cx.capture_screenshot(window)
                .expect("capture gallery")
                .save(dir.join(&file))
                .expect("save gallery");
            files.push(file);
        };
        save(cx, "");
        let click = |cx: &mut VisualTestAppContext, x, y| {
            cx.simulate_click(window, point(px(x), px(y)), Modifiers::default());
            settle(cx);
        };
        match index {
            0 => {
                for (i, variant) in ["primary", "secondary", "ghost", "destructive", "removal"]
                    .iter()
                    .enumerate()
                {
                    let pos = point(px(202.), px(244. + 56. * i as f32));
                    cx.simulate_mouse_move(window, pos, None, Modifiers::default());
                    save(cx, &format!("_{variant}_hover"));
                    cx.simulate_mouse_down(
                        window,
                        pos,
                        gpui::MouseButton::Left,
                        Modifiers::default(),
                    );
                    save(cx, &format!("_{variant}_pressed"));
                    // Release outside to leave the preview unchanged.
                    cx.simulate_mouse_up(
                        window,
                        point(px(2.), px(2.)),
                        gpui::MouseButton::Left,
                        Modifiers::default(),
                    );
                }
            }
            1 => {
                click(cx, 245., 246.);
                save(cx, "_focus");
                cx.simulate_input(window, "Studio");
                save(cx, "_filled");
            }
            2 => {
                click(cx, 201., 413.);
                click(cx, 201., 468.);
                save(cx, "_toggled");
                click(cx, 225., 356.);
                save(cx, "_menu");
            }
            3 => {
                click(cx, 221., 468.);
                save(cx, "_confirm");
            }
            _ => {}
        }
        cx.update_window(window, |_, w, _| w.remove_window())
            .expect("close gallery");
        cx.run_until_parked();
    }
    files
}
