//! Settings › App: this desktop app alone, whichever server it talks to: how it looks, which
//! version it runs, and Developer mode.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use gpui_component::{Disableable, Sizable as _, switch::Switch, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::theme::{AppearancePreference, RushTheme, secondary_button};
use crate::updates::AppPhase;

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, segmented_control, settings_group,
    settings_row, status_line,
};

pub fn render_app_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let appearance = state.appearance;
    let developer_mode = state.developer_mode;
    let feedback = state.updates.desktop_feedback();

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
        [Switch::new("settings-developer-mode")
            .checked(developer_mode)
            .small()
            .color(rush.accent)
            .on_change(move |checked: &bool, _, cx| {
                let on = *checked;
                app_for_developer.update(cx, |s, cx| s.set_developer_mode(on, cx));
            })
            .into_any_element()],
        rush,
    )
    .into_any_element();

    let mut rows = vec![
        appearance_row,
        render_version_row(view, rush, cx),
        developer_row,
    ];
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
        .child(settings_group(None, None, None, rows, rush))
        .into_any_element()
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
    let busy = checking || downloading;
    let release = updates.desktop_release.is_some();
    let failed = updates.desktop_feedback().is_some_and(|(_, error)| error);
    let checked = updates.desktop_checked;
    let newer = updates
        .desktop_release
        .as_ref()
        .map(|release| format!("v{}", release.version));
    let (tone, status) = if busy {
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
                .label("Update desktop app")
                .disabled(busy)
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
