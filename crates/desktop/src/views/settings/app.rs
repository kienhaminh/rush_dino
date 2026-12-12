//! Settings › App: this desktop app alone, whichever server it talks to: how it looks, which
//! version it runs, and Developer mode.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use gpui_component::{Disableable, Sizable as _, switch::Switch, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::theme::{AppearancePreference, RushTheme};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, segmented_control, settings_group,
    settings_row, soft_button, status_line,
};

pub fn render_app_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let state = view.app_state.read(cx);
    let appearance = state.appearance;
    let developer_mode = state.developer_mode;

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
    if let Some((message, is_error)) = view.desktop_update_feedback.as_ref() {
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
    let (tone, status) = if view.desktop_update_busy {
        (
            DotTone::Live,
            if view.desktop_update_downloading {
                "Preparing update"
            } else {
                "Checking for updates"
            },
        )
    } else if view
        .desktop_update_feedback
        .as_ref()
        .is_some_and(|(_, error)| *error)
    {
        (DotTone::Bad, "Update unavailable")
    } else if view.desktop_release.is_some() {
        (DotTone::Live, "Update available")
    } else if view.desktop_update_checked {
        (DotTone::Ok, "Up to date")
    } else {
        (DotTone::Idle, "Not checked")
    };
    let newer = view
        .desktop_release
        .as_ref()
        .map(|release| format!("v{}", release.version));
    let check = crate::theme::action_icon(
        "settings-desktop-update-check",
        KitIcon::RotateCw,
        "Check for desktop updates",
    )
    .loading(view.desktop_update_busy && !view.desktop_update_downloading)
    .disabled(view.desktop_update_busy)
    .on_click(cx.listener(|this, _, _, cx| this.check_desktop_updates(cx)));
    let mut actions = vec![check.into_any_element()];
    if view.desktop_release.is_some() {
        actions.push(
            soft_button("settings-desktop-update-install", cx, rush)
                .label("Update desktop app")
                .disabled(view.desktop_update_busy)
                .on_click(
                    cx.listener(|this, _, window, cx| this.download_desktop_update(window, cx)),
                )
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
