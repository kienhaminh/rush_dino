//! Settings › App: this desktop app alone, whichever server it talks to: how it looks, which
//! version it runs, and Developer mode.

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement,
    PathPromptOptions, StatefulInteractiveElement as _, Styled, div,
};
use gpui_component::{Disableable, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::runtime::updates::AppPhase;
use crate::shell::tray::{self, MenuBarPrefs};
use crate::state::AppState;
use crate::theme::{
    AppearancePreference, RushTheme, ghost_button, grouped_rows, secondary_button, toggle,
};
use crate::views::chat::message_row::operator_avatar_sized;

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, segmented_control, settings_row,
    settings_row_with_leading, status_line,
};

fn open_avatar_picker(app_state: Entity<AppState>, cx: &mut App) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Choose avatar".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = paths.await
            && let Some(path) = paths.into_iter().next()
        {
            app_state.update(cx, |state, cx| {
                state.upload_operator_avatar(path, cx);
            });
        }
    })
    .detach();
}

fn render_avatar_row(view: &SettingsView, rush: &RushTheme, cx: &App) -> AnyElement {
    let state = view.app_state.read(cx);
    let has_avatar = state.operator_avatar_path.is_some();

    let app_for_preview = view.app_state.clone();
    let preview = div()
        .id("settings-operator-avatar-preview")
        .flex_shrink_0()
        .cursor_pointer()
        .tooltip(|window, cx| Tooltip::new("Choose avatar photo").build(window, cx))
        .on_click(move |_, _, cx| open_avatar_picker(app_for_preview.clone(), cx))
        .child(operator_avatar_sized(36.0, *rush, cx))
        .into_any_element();

    let app_for_upload = view.app_state.clone();
    let mut actions = vec![
        secondary_button("settings-operator-avatar-upload")
            .label(if has_avatar {
                "Change Photo"
            } else {
                "Upload Photo"
            })
            .on_click(move |_, _, cx| open_avatar_picker(app_for_upload.clone(), cx))
            .into_any_element(),
    ];
    if has_avatar {
        let app_for_remove = view.app_state.clone();
        actions.push(
            ghost_button("settings-operator-avatar-remove")
                .label("Remove")
                .on_click(move |_, _, cx| {
                    app_for_remove.update(cx, |s, cx| s.remove_operator_avatar(cx));
                })
                .into_any_element(),
        );
    }

    settings_row_with_leading(
        Some(preview),
        "Your avatar",
        None,
        Some("Shown next to your messages in Home, Groups, and File chats.".to_owned()),
        actions,
        rush,
    )
    .into_any_element()
}

pub fn render_app_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let appearance = state.appearance;
    let developer_mode = state.developer_mode;
    let avatar_error = state.operator_avatar_error.clone();
    let feedback = state
        .updates
        .desktop_feedback()
        .or_else(|| state.update_inputs().app_block().map(|e| (e, true)));

    let app_for_appearance = view.app_state.clone();
    let appearance_row = settings_row(
        "Appearance",
        None,
        None,
        [segmented_control(
            "settings-appearance",
            &[
                (AppearancePreference::System, "System"),
                (AppearancePreference::Light, "Light"),
                (AppearancePreference::Dark, "Dark"),
            ],
            appearance,
            rush,
            move |pref, window, cx| {
                app_for_appearance.update(cx, |s, cx| s.set_appearance(pref, Some(window), cx));
            },
        )],
        rush,
    )
    .into_any_element();

    let app_for_developer = view.app_state.clone();
    let developer_row = settings_row(
        "Developer mode",
        None,
        Some("Show technical details, message traces and extra Usage tabs.".to_owned()),
        [toggle("settings-developer-mode", rush)
            .checked(developer_mode)
            .on_change(move |checked: &bool, _, cx| {
                let on = *checked;
                app_for_developer.update(cx, |s, cx| s.set_developer_mode(on, cx));
            })
            .into_any_element()],
        rush,
    )
    .into_any_element();

    let mut rows = vec![render_avatar_row(view, rush, cx), appearance_row];
    rows.extend(menu_bar_rows(rush, cx));
    rows.push(render_version_row(view, rush, cx));
    rows.push(developer_row);
    if let Some(err) = avatar_error {
        rows.push(
            div()
                .py_3()
                .child(inline_feedback(&err, true, rush))
                .into_any_element(),
        );
    }
    if let Some((message, is_error)) = feedback.as_ref() {
        rows.push(
            div()
                .py_3()
                .child(inline_feedback(message, *is_error, rush))
                .into_any_element(),
        );
    }

    v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("App", rush))
        .child(grouped_rows(rows, rush))
        .into_any_element()
}

/// The icon in the menu bar and the keys that open its panel, where there is a menu bar.
fn menu_bar_rows(rush: &RushTheme, cx: &App) -> Vec<AnyElement> {
    let Some(prefs) = cx.try_global::<MenuBarPrefs>().copied() else {
        return Vec::new();
    };
    let icon = settings_row(
        "Menu bar icon",
        None,
        Some(
            "Message Dino and see what your bots are doing from the menu bar. While it's on, \
             closing the window keeps RushDino running."
                .to_owned(),
        ),
        [toggle("settings-menu-bar-icon", rush)
            .checked(prefs.icon)
            .on_change(|on: &bool, _, cx| tray::set_icon(*on, cx))
            .into_any_element()],
        rush,
    );
    let mut rows = vec![icon.into_any_element()];
    // The keys open the icon's panel, so there is nothing to choose without it.
    if prefs.icon {
        let keys = tray::SHORTCUT;
        let detail = if tray::shortcut_taken(cx) {
            format!("Another app already uses {keys}.")
        } else {
            format!("Press {keys} in any app to message Dino.")
        };
        let shortcut = settings_row(
            "Open from any app",
            None,
            Some(detail),
            [toggle("settings-menu-bar-shortcut", rush)
                .checked(prefs.shortcut)
                .on_change(|on: &bool, _, cx| tray::set_shortcut(*on, cx))
                .into_any_element()],
            rush,
        );
        rows.push(shortcut.into_any_element());
    }
    rows
}

/// "RushDino 0.1.4" and whether a newer desktop app is out, with a quiet check and, when one
/// is, **Update desktop app**.
fn render_version_row(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let updates = &view.app_state.read(cx).updates;
    let downloading = updates.app == AppPhase::Working;
    let checking = updates.desktop_checking;
    let busy =
        checking || downloading || updates.work == crate::runtime::updates::ServerWork::Installing;
    let release = updates.desktop_release.is_some();
    let blocked = view
        .app_state
        .read(cx)
        .update_inputs()
        .app_block()
        .is_some();
    let failed = blocked || updates.desktop_feedback().is_some_and(|(_, error)| error);
    let checked = updates.desktop_checked;
    let newer = updates
        .desktop_release
        .as_ref()
        .map(|release| format!("v{}", release.version));
    let (tone, status) = if checking || downloading {
        (
            DotTone::Live,
            if downloading {
                "Preparing update"
            } else {
                "Checking for updates"
            },
        )
    } else if failed {
        (DotTone::Bad, "Update unavailable")
    } else if release {
        (DotTone::Live, "Update available")
    } else if checked {
        (DotTone::Ok, "Up to date")
    } else {
        (DotTone::Idle, "Not checked")
    };
    let app_state = view.app_state.clone();
    let check = crate::theme::action_icon(
        "settings-desktop-update-check",
        KitIcon::RotateCw,
        "Check for desktop updates",
    )
    .loading(checking)
    .disabled(busy)
    .on_click(move |_, _, cx| {
        app_state.update(cx, |s, cx| s.check_desktop_update(true, cx));
    });
    let mut actions = vec![check.into_any_element()];
    if release {
        let app_state = view.app_state.clone();
        actions.push(
            secondary_button("settings-desktop-update-install")
                .label("Update Desktop App")
                .disabled(busy || blocked)
                .on_click(move |_, _, cx| {
                    app_state.update(cx, |s, cx| s.update_app(cx));
                })
                .into_any_element(),
        );
    }
    settings_row(
        format!("RushDino {}", env!("CARGO_PKG_VERSION")),
        Some(status_line(tone, status, newer.as_deref(), true, rush)),
        None,
        actions,
        rush,
    )
    .into_any_element()
}
