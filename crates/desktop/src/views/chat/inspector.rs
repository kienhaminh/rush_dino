use gpui::{
    Anchor, AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex, popover::Popover,
    scroll::ScrollableElement as _, spinner::Spinner, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{
    AgentSummary, ConversationRun, WorkMark, effort_label, effort_options, selected_effort_index,
    task_status_label, telegram_summary, work_items,
};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, DISABLED_OPACITY, RADIUS_MD, RADIUS_PILL, RushTheme, SmoothHoverExt as _,
    TYPE_MICRO, TYPE_SECONDARY, ThemeButton, detail_heading, ghost_button, icon_button,
    secondary_button,
};
use crate::views::chat::avatar_picker::avatar_picker;
use crate::views::chat::model_picker::ModelPicker;
use crate::views::chat::routines::open_routines_dialog;
use crate::views::chat::telegram::open_telegram_dialog;
use crate::views::chat::view::ChatView;
use crate::views::inspector_box::{INSPECTOR_ROW_HEIGHT, INSPECTOR_ROW_PAD_X, inspector_section};

/// Bot info column with avatar and name, Work, Suggested, Communication and Setup.
pub fn render_inspector(view: &ChatView, cx: &mut Context<ChatView>) -> Option<AnyElement> {
    if !view.inspector_open() {
        return None;
    }

    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let active_bot_id = app_state
        .active_bot_id
        .as_deref()
        .unwrap_or("main")
        .to_owned();
    let agent = app_state
        .agents
        .iter()
        .find(|a| a.matches_id(&active_bot_id))
        .cloned();

    let bot_name = agent.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| {
        if active_bot_id == "main" {
            "Dino".to_owned()
        } else {
            active_bot_id.clone()
        }
    });

    let work = work_items(&app_state.bot_tasks, &active_bot_id, agent.as_ref());
    let mut queued = 0;
    let work_total = work.len();
    let work_visible = view.work_visible();
    let has_more_work = work_total > work_visible;
    let work_rows: Vec<AnyElement> = work
        .into_iter()
        .take(work_visible)
        .enumerate()
        .map(|(index, item)| {
            let meta = if item.status == "todo" {
                queued += 1;
                format!("Queued (#{queued})")
            } else {
                task_status_label(&item.status).to_owned()
            };
            let task_id = Some(item.id.clone());
            let open = secondary_button(("inspector-work", index))
                .icon(KitIcon::Columns3)
                .label("Open")
                .accessibility_label(format!("Open task: {}", item.title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let task_id = task_id.clone();
                    this.app_state()
                        .update(cx, |s, cx| s.open_board_task(task_id, cx));
                }));
            work_row(item.mark, item.title, meta, rush)
                .child(open)
                .into_any_element()
        })
        .collect();
    // Until the server's first answers, rows hold their shapes (`loading`).
    let loading = app_state.awaiting_first_answer(app_state.agents_loaded);
    let work_loading =
        work_rows.is_empty() && app_state.awaiting_first_answer(app_state.work_loaded);
    let work_status = if !work_rows.is_empty() || work_loading {
        None
    } else if let Some(err) = app_state.work_error.clone() {
        Some(err)
    } else {
        Some("No tasks assigned.".to_owned())
    };
    let telegram = app_state.telegram_status.get(&active_bot_id);
    let telegram_line = telegram_summary(telegram);
    let (telegram_icon, telegram_action) = match telegram.map(|s| s.state.as_str()) {
        Some("connected" | "pairing" | "error") => (KitIcon::Settings, "Manage"),
        _ => (KitIcon::Link, "Connect"),
    };

    let needs_provider = view.app_state().read(cx).needs_model_provider();
    let mut settings = Vec::new();
    if let Some(agent) = agent.clone() {
        let app = view.app_state().clone();
        let summary = if agent.system_prompt.trim().is_empty() {
            "Add personality".to_owned()
        } else {
            agent
                .system_prompt
                .trim()
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        settings.push(
            property_row("Personality", summary, rush)
                .child(
                    secondary_button("inspector-personality")
                        .icon(KitIcon::Pencil)
                        .label("Edit")
                        .accessibility_label("Edit personality")
                        .on_click(move |_, window, cx| {
                            super::personality::open(app.clone(), agent.clone(), window, cx);
                        }),
                )
                .into_any_element(),
        );
    }
    {
        let bot_id = active_bot_id.clone();
        let bot_name = bot_name.clone();
        settings.push(
            property_row("Telegram", telegram_line, rush)
                .child(
                    secondary_button("inspector-telegram")
                        .icon(telegram_icon)
                        .label(telegram_action)
                        .accessibility_label(format!("{telegram_action} Telegram"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            open_telegram_dialog(
                                this.app_state().clone(),
                                bot_id.clone(),
                                bot_name.clone(),
                                window,
                                cx,
                            );
                        })),
                )
                .into_any_element(),
        );
    }
    if loading {
        settings = (0..3)
            .map(|n| skeleton_property_row("inspector-setting-skeleton", n, rush, cx))
            .collect();
    } else if !needs_provider {
        settings.extend(setup_rows(
            view.app_state().clone(),
            view.model_picker().clone(),
            agent.as_ref(),
            &active_bot_id,
            cx,
        ));
    }

    Some(
        div()
            .relative()
            .w(relative(0.34))
            .min_w(px(340.0))
            .max_w(px(400.0))
            .h_full()
            .flex_shrink_0()
            .bg(rush.canvas)
            .border_l_1()
            .border_color(rush.hair)
            .child(
                v_flex()
                    .id("chat-inspector-scroll")
                    .size_full()
                    .px_4()
                    .pb_4()
                    .gap_4()
                    .overflow_y_scrollbar()
                    // The panel's blank top drags the window; it scrolls away with the panel.
                    .child(
                        crate::shell::window_drag(div().id("chat-inspector-top"))
                            .w_full()
                            .h(px(20.0))
                            .flex_shrink_0(),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .pt(px(72.0))
                            .pb(px(56.0))
                            .when(loading, |column| {
                                column
                                    .child(crate::theme::skeleton_circle(
                                        "inspector-avatar-skeleton",
                                        px(INSPECTOR_AVATAR_SIZE),
                                        &rush,
                                        cx,
                                    ))
                                    .child(div().pt_1().child(crate::theme::skeleton_text(
                                        "inspector-name-skeleton",
                                        px(96.0),
                                        crate::theme::TYPE_TITLE,
                                        &rush,
                                        cx,
                                    )))
                            })
                            .when(!loading, |column| {
                                column.child(avatar_picker(
                                    view.app_state().clone(),
                                    agent.as_ref(),
                                    &active_bot_id,
                                    INSPECTOR_AVATAR_SIZE,
                                    cx,
                                ))
                            })
                            .when_some(agent.as_ref(), |column, agent| {
                                column
                                    .child(super::main_name::identity_field(view, agent, rush, cx))
                            })
                            .when(agent.is_none() && !loading, |column| {
                                column.child(
                                    crate::theme::page_title(div())
                                        .text_color(rush.text)
                                        .child(bot_name.clone()),
                                )
                            }),
                    )
                    .child(inspector_section(
                        "Task queue",
                        v_flex().w_full().children(
                            work_rows
                                .into_iter()
                                .chain(work_loading.then(|| {
                                    skeleton_property_row("inspector-work-skeleton", 0, rush, cx)
                                }))
                                .chain(work_status.map(|text| {
                                    h_flex()
                                        .h(px(INSPECTOR_ROW_HEIGHT))
                                        .px(px(INSPECTOR_ROW_PAD_X))
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(text)
                                        .into_any_element()
                                }))
                                .chain(has_more_work.then(|| {
                                    h_flex()
                                        .w_full()
                                        .justify_center()
                                        .child(
                                            ghost_button("inspector-work-more")
                                                .label("Show more")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_more_work(cx);
                                                })),
                                        )
                                        .into_any_element()
                                })),
                        ),
                        rush,
                    ))
                    .child(suggested_section(
                        view.suggested_hidden(),
                        &active_bot_id,
                        &bot_name,
                        rush,
                        cx,
                    ))
                    .child(inspector_section(
                        "Configuration",
                        v_flex().w_full().children(settings),
                        rush,
                    )),
            )
            .child(
                // Round close control floating top-right: `canvas` with a `hair` ring (mock `.ins .x`).
                // Same inset from the top and the right, centred on the chat's bot pill.
                div()
                    .absolute()
                    .top(px(CLOSE_INSET))
                    .right(px(CLOSE_INSET))
                    .child(
                        icon_button("chat-inspector-close")
                            .icon(IconName::Close)
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(RADIUS_PILL)
                            .bg(rush.canvas)
                            .border_1()
                            .border_color(rush.hair)
                            .tooltip("Close panel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_inspector(cx);
                            })),
                    ),
            )
            .into_any_element(),
    )
}

/// Top and right inset of the close control: centres the 28px button on the bot pill's row
/// (the header's top room plus half of the 46px row, less half the button).
const CLOSE_INSET: f32 = super::transcript::HEADER_PILL_TOP + (46.0 - 28.0) / 2.0;

const INSPECTOR_AVATAR_SIZE: f32 = 144.0;

/// "Suggested" shortcuts with a Hide/Show toggle (mock `.sg`): the bot's routines dialog.
fn suggested_section(
    hidden: bool,
    bot_id: &str,
    bot_name: &str,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let toggle = div()
        .id("inspector-suggested-toggle")
        .ml_auto()
        .px_1()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_subtle)
        .smooth()
        .hover_text(rush.text)
        .on_click(cx.listener(|this, _, _, cx| this.toggle_suggested(cx)))
        .child(if hidden { "Show" } else { "Hide" });
    let bot_id = bot_id.to_owned();
    let bot_name = bot_name.to_owned();
    let row = property_row("Routine", "Schedule recurring work", rush).child(
        secondary_button("inspector-suggest-routine")
            .icon(KitIcon::Plus)
            .label("Create")
            .accessibility_label("Create a routine")
            .on_click(cx.listener(move |this, _, window, cx| {
                open_routines_dialog(
                    this.app_state().clone(),
                    bot_id.clone(),
                    bot_name.clone(),
                    true,
                    window,
                    cx,
                );
            })),
    );
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .child(detail_heading("Suggested", &rush).px(px(2.0)))
                .child(toggle),
        )
        .when(!hidden, |this| this.child(row))
        .into_any_element()
}

/// Setup rows (web `BotModelSettings`): `Model` and reasoning `Effort` selects that open a
/// popup menu and save on pick; they are disabled for Dino while its turn runs.
fn setup_rows(
    app_state: gpui::Entity<crate::state::AppState>,
    picker: gpui::Entity<ModelPicker>,
    agent: Option<&AgentSummary>,
    agent_id: &str,
    cx: &mut Context<ChatView>,
) -> Vec<AnyElement> {
    let rush = *cx.rush_theme();
    let state = app_state.read(cx);
    let Some(agent) = agent else {
        return vec![
            h_flex()
                .h(px(INSPECTOR_ROW_HEIGHT))
                .px(px(INSPECTOR_ROW_PAD_X))
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Loading bot setup…")
                .into_any_element(),
        ];
    };
    let non_empty = |v: &Option<String>| v.clone().filter(|s| !s.trim().is_empty());
    let profiles = state.provider_profiles.clone();
    let active_profile = non_empty(&agent.profile_id)
        .filter(|id| profiles.iter().any(|p| &p.id == id))
        .or_else(|| profiles.first().map(|p| p.id.clone()));
    let model = non_empty(&agent.model).or_else(|| non_empty(&agent.resolved_model));
    let catalog = active_profile
        .as_ref()
        .and_then(|id| state.provider_models.get(id))
        .map(Vec::as_slice);
    let model_label = model.as_deref().map_or_else(
        || "Default model".to_owned(),
        |id| {
            catalog
                .and_then(|models| models.iter().find(|m| m.id == id))
                .map(|m| m.label())
                .unwrap_or_else(|| id.to_owned())
        },
    );
    let effort = model.as_deref().and_then(|id| {
        let saved = agent.effort.as_deref();
        let (options, _) = effort_options(catalog, Some(id), saved);
        options
            .get(selected_effort_index(&options, saved))
            .map(|e| effort_label(e))
    });
    // A save in flight does not lock Setup: locking would close the open model picker (where
    // effort is picked too) for a moment, a flicker on every pick.
    let locked = agent_id == "main"
        && state
            .conversation_state
            .as_ref()
            .and_then(|c| c.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);

    // Model: the shared two-column picker popover (web `ModelPicker`).
    let model_menu = {
        let picker = picker.clone();
        let open = picker.read(cx).is_open() && !locked;
        Popover::new("inspector-setup-model-popover")
            .anchor(Anchor::BottomRight)
            .appearance(false)
            .open(open)
            .on_open_change({
                let picker = picker.clone();
                move |open, window, cx| {
                    picker.update(cx, |p, cx| p.set_open(*open, window, cx));
                }
            })
            .trigger(setup_select(
                "inspector-setup-model",
                model_label,
                effort,
                locked,
                rush,
            ))
            .content(move |_, _, _| picker.clone())
    };

    vec![
        property_row("Model", "Model and effort", rush)
            .child(div().min_w_0().child(model_menu))
            .into_any_element(),
    ]
}

/// Borderless select trigger (web `SelectTrigger` ghost): value, then a chevron.
fn setup_select(
    id: &'static str,
    value: String,
    effort: Option<&'static str>,
    disabled: bool,
    rush: RushTheme,
) -> ThemeButton {
    ghost_button(id)
        .disabled(disabled)
        .tooltip(value.clone())
        .child(
            h_flex()
                .max_w(px(176.0))
                .gap_1()
                .items_center()
                .text_color(rush.text_muted)
                .when(disabled, |this| this.opacity(DISABLED_OPACITY))
                .child(div().min_w_0().truncate().child(value))
                .when_some(effort, |row, label| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_color(rush.text_muted)
                            .child(label),
                    )
                })
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(crate::theme::ICON_SM)
                        .text_color(rush.icon),
                ),
        )
}

/// Keep the value readable on the narrowest inspector without truncating its label.
fn property_row(label: &'static str, hint: impl Into<gpui::SharedString>, rush: RushTheme) -> Div {
    h_flex()
        .w_full()
        .px(px(INSPECTOR_ROW_PAD_X))
        .py_3()
        .gap_2()
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(label),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .truncate()
                        .child(hint.into()),
                ),
        )
}

/// A [`property_row`] before its data arrives: its label and hint as skeleton lines.
fn skeleton_property_row(
    id: &'static str,
    n: usize,
    rush: RushTheme,
    cx: &gpui::App,
) -> AnyElement {
    crate::theme::skeleton_row(id, n, None, TYPE_SECONDARY, Some(TYPE_MICRO), &rush, cx)
        .px(px(INSPECTOR_ROW_PAD_X))
        .py_3()
        .into_any_element()
}

/// Task status, title and metadata beside the Open button.
fn work_row(mark: WorkMark, title: String, meta: String, rush: RushTheme) -> Div {
    h_flex()
        .w_full()
        .gap(px(10.0))
        .py_3()
        .px(px(INSPECTOR_ROW_PAD_X))
        .items_center()
        .child(
            div()
                .size(px(16.0))
                .flex_shrink_0()
                .self_start()
                .mt(px(1.0))
                .flex()
                .items_center()
                .justify_center()
                .child(work_mark(mark, rush)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(meta),
                ),
        )
}

/// In progress: spinner; blocked or in review: `attentionFill` dot; to do: an empty ring.
fn work_mark(mark: WorkMark, rush: RushTheme) -> AnyElement {
    match mark {
        WorkMark::Running => Spinner::new()
            .with_size(px(12.0))
            .color(rush.text_muted)
            .into_any_element(),
        WorkMark::Waiting => div()
            .size(px(8.0))
            .rounded(RADIUS_PILL)
            .bg(rush.attention_fill)
            .into_any_element(),
        WorkMark::Todo => div()
            .size(px(10.0))
            .rounded(RADIUS_PILL)
            .border_1()
            .border_color(rush.border_strong)
            .into_any_element(),
    }
}
