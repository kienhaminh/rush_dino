//! The footer's update button and its popover. The button (28px, beside Settings) shows only
//! when there is something to do; the popover opens above it with one row per part that has an
//! update. Which state and which rows is [`crate::runtime::updates::decide`]; this file only draws it.

use gpui::{
    Anchor, AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, Selectable as _, Sizable as _, h_flex, spinner::Spinner, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::runtime::updates::decide::{
    Action, ButtonSpec, FooterState, Part, PopoverSpec, RowSpec, RowStatus, Tone, UpdateView,
};
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::popover::{Popover, in_page, popover_theme};
use crate::theme::{
    ActiveRushTheme, RushTheme, TYPE_MICRO, TYPE_SECONDARY, ghost_button, primary_button,
    secondary_button,
};

/// The popover stays inside the sidebar: its width less this margin on each side.
const POPOVER_MARGIN: f32 = 8.0;
/// Title, note and part names line up after the 16px state icon and its 8px gap.
const TEXT_INSET: f32 = 24.0;

/// The update button for the sidebar footer (28px, between the spacer and the Settings
/// button), or `None` when there is nothing to do. The footer calls this on every render.
pub fn footer_button(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let (view, open) = {
        let state = app_state.read(cx);
        (state.update_view()?, state.updates.open)
    };
    Some(render_button(app_state, view, open, cx))
}

/// The state's tint: accent for ready and installing, danger for failed and mismatch, the
/// quiet icon colour for the up-to-date and checking notes.
fn tint(state: FooterState, rush: &RushTheme) -> gpui::Hsla {
    match state {
        FooterState::Ready | FooterState::Installing => rush.accent,
        FooterState::Failed | FooterState::Mismatch => rush.danger,
        FooterState::Checking | FooterState::UpToDate => rush.icon,
    }
}

fn state_icon(state: FooterState, rush: &RushTheme) -> AnyElement {
    let color = tint(state, rush);
    match state {
        FooterState::Installing | FooterState::Checking => {
            Spinner::new().small().color(color).into_any_element()
        }
        FooterState::Failed | FooterState::Mismatch => Icon::new(KitIcon::CircleAlert)
            .size(crate::theme::ICON_LG)
            .text_color(color)
            .into_any_element(),
        FooterState::UpToDate => Icon::new(KitIcon::CircleCheck)
            .size(crate::theme::ICON_LG)
            .text_color(color)
            .into_any_element(),
        FooterState::Ready => Icon::new(KitIcon::CircleArrowDown)
            .size(crate::theme::ICON_LG)
            .text_color(color)
            .into_any_element(),
    }
}

fn render_button(
    app_state: &Entity<AppState>,
    view: UpdateView,
    open: bool,
    cx: &App,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let tooltip = view.tooltip();
    let toggle = app_state.clone();
    let trigger = crate::theme::icon_button("sidebar-updates")
        .p_0()
        .selected(open)
        .tooltip(tooltip)
        .child(state_icon(view.footer, &rush));

    let content_state = app_state.clone();
    let spec = view.popover;
    Popover::new("sidebar-updates-popover", trigger, move |window, cx| {
        popover_card(&content_state, &spec, window, cx)
    })
    .anchor(Anchor::BottomRight)
    .open(open, move |open, _, cx| {
        toggle.update(cx, |s, cx| s.set_updates_open(*open, cx));
    })
    .into_any_element()
}

fn popover_card(
    app_state: &Entity<AppState>,
    spec: &PopoverSpec,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let rush = popover_theme(window, cx);
    let title_icon = match spec.tone {
        Tone::Danger => state_icon(FooterState::Failed, &rush),
        Tone::Neutral => state_icon(FooterState::UpToDate, &rush),
        Tone::Accent if spec.rows.iter().any(|r| r.status == RowStatus::Installing) => {
            state_icon(FooterState::Installing, &rush)
        }
        Tone::Accent => state_icon(FooterState::Ready, &rush),
    };

    // What this is about first: the state and what the main button does; then one row per
    // part; then the buttons.
    let header = v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(title_icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(spec.title.clone()),
                ),
        )
        .when_some(spec.note.clone(), |this, note| {
            this.child(
                div()
                    .pl(px(TEXT_INSET))
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(note),
            )
        });
    let rows = v_flex().w_full().gap_3().children(
        spec.rows
            .iter()
            .enumerate()
            .map(|(ix, row)| update_row(app_state, ix, row, &rush)),
    );
    let buttons =
        h_flex()
            .w_full()
            .gap_1p5()
            .justify_end()
            .children(spec.buttons.iter().enumerate().map(|(ix, spec)| {
                action_button(
                    app_state,
                    SharedString::from(format!("update-action-{ix}")),
                    spec,
                )
            }));
    v_flex()
        .id("sidebar-updates-card")
        .w(super::sidebar_state::APP_SIDEBAR_WIDTH - px(2.0 * POPOVER_MARGIN))
        .gap_4()
        .p_4()
        .child(header)
        .when(!spec.rows.is_empty(), |this| this.child(rows))
        .child(buttons)
        .into_any_element()
}

/// One part: its icon, its name over `from → to` and an optional hint, and on the right its own
/// button when two parts update.
fn update_row(
    app_state: &Entity<AppState>,
    ix: usize,
    row: &RowSpec,
    rush: &RushTheme,
) -> AnyElement {
    let icon = match row.part {
        Part::App => KitIcon::Monitor,
        Part::Server => KitIcon::Server,
    };
    let versions = match (&row.from, &row.to) {
        (Some(from), Some(to)) => Some(format!("{from} → {to}")),
        (Some(from), None) => Some(from.clone()),
        (None, Some(to)) => Some(to.clone()),
        (None, None) => None,
    };
    let hint_color = if row.status == RowStatus::Failed {
        rush.danger
    } else {
        rush.text_muted
    };
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_start()
                .child(
                    div().flex_shrink_0().pt(px(1.0)).child(
                        Icon::new(icon)
                            .size(crate::theme::ICON_LG)
                            .text_color(rush.icon),
                    ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(row.title.clone()),
                        )
                        .when_some(versions, |this, versions| {
                            this.child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(versions),
                            )
                        })
                        .when_some(row.hint.clone(), |this, hint| {
                            this.child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(hint_color)
                                    .child(hint),
                            )
                        }),
                ),
        )
        .when_some(row.action.as_ref(), |this, action| {
            this.child(div().flex_shrink_0().child(action_button(
                app_state,
                SharedString::from(format!("update-row-{ix}")),
                action,
            )))
        })
        .into_any_element()
}

/// A popover button: the one primary action in the inverse style, "Later" as ghost, the
/// per-row Update as a secondary button.
pub(crate) fn action_button(
    app_state: &Entity<AppState>,
    id: SharedString,
    spec: &ButtonSpec,
) -> AnyElement {
    let state = app_state.clone();
    let action = spec.action.clone();
    let button = if spec.primary {
        primary_button(id)
    } else if spec.label == "Update" {
        secondary_button(id)
    } else {
        ghost_button(id)
    };
    button
        .label(spec.label.clone())
        .on_click(move |_, window, cx| {
            if matches!(action, Action::DeployServer | Action::DeployBoth) {
                let (state, both) = (state.clone(), action == Action::DeployBoth);
                in_page(window, cx, move |window, cx| {
                    confirm_hosted_update(state, both, window, cx);
                });
                return;
            }
            state.update(cx, |s, cx| s.run_update_action(action.clone(), cx));
        })
        .into_any_element()
}

/// Confirm the restart against the server and deployment shown when the dialog opened. With
/// `then_app` the app updates after the server.
pub(crate) fn confirm_hosted_update(
    state: Entity<AppState>,
    then_app: bool,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    let (identity, revision, deployment, target, app) = {
        let s = state.read(cx);
        (
            s.server_identity(),
            s.updates.server_scope_revision,
            s.updates
                .server_status
                .as_ref()
                .and_then(|s| s.hosted_update.as_ref())
                .map(|h| h.deployment_id.clone()),
            s.updates.latest_server.clone(),
            s.updates.desktop_version(),
        )
    };
    let (title, body, action) = if then_app {
        (
            "Update server and app?",
            "The server restarts first, then the app updates. A busy server declines the request.",
            "Update both",
        )
    } else {
        (
            "Update server?",
            "The server restarts on the new version. A busy server declines the request.",
            "Update server",
        )
    };
    crate::theme::confirm_dialog(
        crate::theme::Confirm {
            title: title.into(),
            body: body.into(),
            action: action.into(),
            destructive: false,
        },
        move |_, cx| {
            state.update(cx, |s, cx| {
                if s.server_identity() == identity
                    && s.updates.server_scope_revision == revision
                    && s.updates.latest_server == target
                    && (!then_app || s.updates.desktop_version() == app)
                    && s.updates
                        .server_status
                        .as_ref()
                        .and_then(|s| s.hosted_update.as_ref())
                        .map(|h| &h.deployment_id)
                        == deployment.as_ref()
                {
                    s.deploy_hosted_update(then_app, cx);
                }
            });
        },
        window,
        cx,
    );
}

/// The page that covers the whole window while the server is behind this app
/// ([`AppState::server_gated`]): no sidebar, no pages, nothing of the server's to press. It
/// says what is wrong and offers the one way to update this server, another server, and in a
/// development build "Connect anyway", since a build from the branch often runs ahead of the
/// released servers. Its blank area moves the window. `None` when the server's data can show.
pub fn render_server_gate(app_state: &Entity<AppState>, cx: &App) -> Option<AnyElement> {
    let state = app_state.read(cx);
    if !state.server_gated() {
        return None;
    }
    let view = crate::runtime::updates::decide::decide(&state.update_inputs())?;
    let rush = *cx.rush_theme();
    let popover = view.popover;
    let row = popover.rows.first();
    let updating = row.is_some_and(|row| row.status == RowStatus::Installing);
    let versions = row.and_then(|row| row.from.as_deref()).map(|from| {
        format!(
            "Server {from}, app {}.",
            crate::runtime::updates::app_version()
        )
    });
    let detail = [
        popover.note.clone(),
        versions,
        row.and_then(|row| row.hint.clone()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let primary = popover
        .buttons
        .iter()
        .find(|b| b.primary)
        .map(|spec| action_button(app_state, SharedString::from("server-gate-update"), spec));
    let progress = updating.then(|| Spinner::new().small().into_any_element());
    let other = crate::state::REMOTE_SERVERS_ENABLED.then(|| {
        let state = app_state.clone();
        ghost_button("server-gate-other")
            .label("Use Another Server…")
            .on_click(move |_, _, cx| state.update(cx, |s, cx| s.open_server_connect(cx)))
            .into_any_element()
    });
    let anyway = cfg!(debug_assertions).then(|| {
        let state = app_state.clone();
        ghost_button("server-gate-anyway")
            .label("Connect Anyway")
            .on_click(move |_, _, cx| state.update(cx, |s, cx| s.waive_server_gate(cx)))
            .into_any_element()
    });
    let actions = h_flex()
        .gap_2()
        .children(progress)
        .children(primary)
        .children(other)
        .children(anyway)
        .into_any_element();
    Some(
        crate::shell::window_drag(div().id("server-gate"))
            .size_full()
            .bg(rush.canvas)
            .child(crate::theme::notice(popover.title, detail, Some(actions), &rush).p_6())
            .into_any_element(),
    )
}
