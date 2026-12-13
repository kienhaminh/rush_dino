use gpui::{
    Anchor, AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex, popover::Popover,
    scroll::ScrollableElement as _, spinner::Spinner, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{
    AgentSummary, ConversationRun, WorkMark, task_status_label, telegram_summary, work_items,
};
use crate::theme::{
    ActiveRushTheme as _, DISABLED_OPACITY, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_HEADLINE,
    TYPE_MICRO, TYPE_SECONDARY, ghost_button, icon_button, section_label,
};
use crate::views::chat::avatar_picker::avatar_picker;
use crate::views::chat::model_picker::ModelPicker;
use crate::views::chat::view::ChatView;
use crate::views::inspector_box::{
    INSPECTOR_BOX_RADIUS, INSPECTOR_ROW_HEIGHT, INSPECTOR_ROW_PAD_X, INSPECTOR_ROW_RADIUS,
    box_row_corners, inspector_box, inspector_section,
};

/// Bot info column with avatar and name, Work, Suggested, Communication and Setup.
pub fn render_inspector(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    if !view.inspector_open() {
        return None;
    }

    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let developer_mode = app_state.developer_mode;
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

    let below = crate::models::bots_below(&app_state.agents, &active_bot_id);
    let work = work_items(&app_state.bot_tasks, &active_bot_id, &below);
    let work_total = work.len();
    let work_visible = view.work_visible();
    let has_more_work = work_total > work_visible;
    let last_work_row = work_total.min(work_visible).saturating_sub(1);
    let work_rows: Vec<AnyElement> = work
        .into_iter()
        .take(work_visible)
        .enumerate()
        .map(|(index, item)| {
            let status = task_status_label(&item.status);
            // Dino sees the whole team's list and a manager its reports' tasks, so a row from
            // another bot's board also names who it is for.
            let meta = if is_main_id(&active_bot_id)
                || item.assigned_agent.as_deref() != Some(active_bot_id.as_str())
            {
                let who = match item.assigned_agent.as_deref() {
                    Some(id) => agent_display_name(&app_state.agents, id),
                    None => "Unassigned".to_owned(),
                };
                format!("{status} · {who}")
            } else {
                status.to_owned()
            };
            let task_id = Some(item.id.clone());
            let last = index == last_work_row && !has_more_work;
            work_row(index, last, item.mark, item.title, meta, rush)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let task_id = task_id.clone();
                    this.app_state()
                        .update(cx, |s, cx| s.open_board_task(task_id, cx));
                }))
                .into_any_element()
        })
        .collect();
    let work_status = if !work_rows.is_empty() {
        None
    } else if let Some(err) = app_state.work_error.clone() {
        Some(err)
    } else if app_state.work_loaded {
        Some("Nothing on the to-do list.".to_owned())
    } else {
        Some("Loading work…".to_owned())
    };
    let telegram_line = telegram_summary(app_state.telegram_status.get(&active_bot_id));

    let needs_provider = view.app_state().read(cx).needs_model_provider();
    let setup_rows = setup_rows(
        view.app_state().clone(),
        view.model_picker().clone(),
        agent.as_ref(),
        &active_bot_id,
        cx,
    );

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
                            .items_center()
                            .gap_2()
                            .pt(px(64.0))
                            .pb_1()
                            .child(avatar_picker(
                                view.app_state().clone(),
                                agent.as_ref(),
                                &active_bot_id,
                                INSPECTOR_AVATAR_SIZE,
                                cx,
                            ))
                            .when_some(agent.as_ref(), |column, agent| {
                                column
                                    .child(super::main_name::identity_field(
                                        view,
                                        agent,
                                        super::main_name::IdentityKind::Name,
                                        rush,
                                        cx,
                                    ))
                                    .child(super::main_name::identity_field(
                                        view,
                                        agent,
                                        super::main_name::IdentityKind::Label,
                                        rush,
                                        cx,
                                    ))
                            })
                            .when(agent.is_none(), |column| {
                                column.child(
                                    div()
                                        .text_size(TYPE_HEADLINE)
                                        .text_color(rush.text)
                                        .child(bot_name.clone()),
                                )
                            }),
                    )
                    .when_some(agent.clone(), |this, agent| {
                        let app = view.app_state().clone();
                        let summary = if agent.system_prompt.trim().is_empty() {
                            "Add personality".to_owned()
                        } else {
                            agent.system_prompt.clone()
                        };
                        this.child(inspector_section(
                            "Personality",
                            h_flex()
                                .id("inspector-personality")
                                .w_full()
                                .px(px(INSPECTOR_ROW_PAD_X))
                                .py(px(10.0))
                                .gap_2()
                                .items_center()
                                .rounded(px(INSPECTOR_BOX_RADIUS))
                                .border_1()
                                .border_color(rush.hair)
                                .cursor_pointer()
                                .hover(|s| s.bg(rush.fill))
                                .on_click(move |_, window, cx| {
                                    super::personality::open(
                                        app.clone(),
                                        agent.clone(),
                                        window,
                                        cx,
                                    );
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(summary),
                                )
                                .child(
                                    Icon::new(KitIcon::Pencil)
                                        .size(px(16.0))
                                        .text_color(rush.icon),
                                ),
                            rush,
                        ))
                    })
                    .child(inspector_section(
                        "Work",
                        inspector_box(Vec::<AnyElement>::new(), rush)
                            .children(work_rows)
                            .when_some(work_status, |this, text| {
                                this.child(
                                    h_flex()
                                        .h(px(INSPECTOR_ROW_HEIGHT))
                                        .px(px(INSPECTOR_ROW_PAD_X))
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(text),
                                )
                            })
                            .when(has_more_work, |this| {
                                this.child(
                                    h_flex()
                                        .id("inspector-work-more")
                                        .w_full()
                                        .h(px(36.0))
                                        .justify_center()
                                        .items_center()
                                        .rounded_b(px(INSPECTOR_ROW_RADIUS))
                                        .cursor_pointer()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .hover(|s| s.bg(rush.fill))
                                        .active(|s| s.bg(rush.selection))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.show_more_work(cx);
                                        }))
                                        .child("Show more"),
                                )
                            }),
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
                        "Communication",
                        {
                            let bot_id = active_bot_id.clone();
                            let bot_name = bot_name.clone();
                            h_flex()
                                .id("inspector-telegram")
                                .w_full()
                                .gap(px(10.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .items_center()
                                .rounded(px(INSPECTOR_BOX_RADIUS))
                                .border_1()
                                .border_color(rush.hair)
                                .bg(rush.canvas)
                                .cursor_pointer()
                                .hover(|s| s.bg(rush.fill))
                                .active(|s| s.bg(rush.selection))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    crate::views::telegram::open_telegram_dialog(
                                        this.app_state().clone(),
                                        bot_id.clone(),
                                        bot_name.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .tooltip(|window, cx| {
                                    gpui_component::tooltip::Tooltip::new("Telegram")
                                        .build(window, cx)
                                })
                                .child(
                                    crate::brand_logos::render_provider_logo("telegram", 26.0, cx)
                                        .unwrap_or_else(|| {
                                            div().child("Telegram").into_any_element()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text)
                                        .truncate()
                                        .child(telegram_line),
                                )
                                .child(
                                    Icon::new(KitIcon::ChevronRight)
                                        .size(px(16.0))
                                        .flex_shrink_0()
                                        .text_color(rush.icon),
                                )
                        },
                        rush,
                    ))
                    // No model to pick until a provider is connected.
                    .when(!needs_provider, |this| {
                        this.child(inspector_section(
                            "Setup",
                            inspector_box(setup_rows, rush),
                            rush,
                        ))
                    })
                    // Developer mode, Dino only (web `BotPanelDeveloper`).
                    .when(developer_mode && is_main_id(&active_bot_id), |this| {
                        this.child(inspector_section(
                            "Developer",
                            view.dev_panel().clone(),
                            rush,
                        ))
                    }),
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

const INSPECTOR_AVATAR_SIZE: f32 = 112.0;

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
        .text_size(TYPE_SECONDARY)
        .line_height(px(18.0))
        .text_color(rush.text_subtle)
        .hover(|s| s.text_color(rush.text))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_suggested(cx)))
        .child(if hidden { "Show" } else { "Hide" });
    let row = |id: &'static str, icon: KitIcon, label: &'static str| {
        let bot_id = bot_id.to_owned();
        let bot_name = bot_name.to_owned();
        h_flex()
            .id(id)
            .w_full()
            .h(px(INSPECTOR_ROW_HEIGHT))
            .px(px(INSPECTOR_ROW_PAD_X))
            .gap(px(10.0))
            .items_center()
            .rounded(px(INSPECTOR_ROW_RADIUS))
            .cursor_pointer()
            .text_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .hover(|s| s.bg(rush.fill))
            .active(|s| s.bg(rush.selection))
            .on_click(cx.listener(move |this, _, window, cx| {
                crate::views::routines::open_routines_dialog(
                    this.app_state().clone(),
                    bot_id.clone(),
                    bot_name.clone(),
                    true,
                    window,
                    cx,
                );
            }))
            .child(Icon::new(icon).size(px(16.0)).text_color(rush.icon))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(
                Icon::new(KitIcon::ChevronRight)
                    .size(px(16.0))
                    .text_color(rush.icon),
            )
            .into_any_element()
    };
    v_flex()
        .w_full()
        .gap_1p5()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .child(section_label("Suggested", &rush).px(px(2.0)))
                .child(toggle),
        )
        .when(!hidden, |this| {
            this.child(inspector_box(
                [row(
                    "inspector-suggest-routine",
                    KitIcon::Clock,
                    "Create a routine",
                )],
                rush,
            ))
        })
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
                .text_size(TYPE_SECONDARY)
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
    let model = non_empty(&agent.model);
    let resolved = non_empty(&agent.resolved_model);
    let catalog = active_profile
        .as_ref()
        .and_then(|id| state.provider_models.get(id));
    let model_label = match &model {
        Some(id) => catalog
            .and_then(|models| models.iter().find(|m| &m.id == id))
            .map(|m| m.label().to_owned())
            .unwrap_or_else(|| id.clone()),
        None => match &resolved {
            Some(r) => catalog
                .and_then(|models| models.iter().find(|m| &m.id == r))
                .map(|m| m.label().to_owned())
                .unwrap_or_else(|| r.clone()),
            None => "Default model".to_owned(),
        },
    };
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
            .anchor(Anchor::TopRight)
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
                locked,
                rush,
            ))
            .content(move |_, _, _| picker.clone())
    };

    vec![setup_row("Model", model_menu, rush).into_any_element()]
}

/// Borderless select trigger (web `SelectTrigger` ghost, `sm`): value, then a chevron.
fn setup_select(
    id: &'static str,
    value: String,
    disabled: bool,
    rush: RushTheme,
) -> gpui_component::button::Button {
    ghost_button(id).disabled(disabled).child(
        h_flex()
            .max_w(px(176.0))
            .gap_1()
            .items_center()
            .text_color(rush.text_muted)
            .when(disabled, |this| this.opacity(DISABLED_OPACITY))
            .child(div().min_w_0().truncate().child(value))
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(px(12.0))
                    .text_color(rush.icon),
            ),
    )
}

/// Label/value row: label `text`, value `textMuted`, 13px.
fn setup_row(label: &'static str, value: impl IntoElement, rush: RushTheme) -> Div {
    h_flex()
        .w_full()
        .h(px(INSPECTOR_ROW_HEIGHT))
        .pl(px(INSPECTOR_ROW_PAD_X))
        .pr(px(7.0))
        .gap_2()
        .items_center()
        .justify_between()
        .text_size(TYPE_SECONDARY)
        .child(div().flex_shrink_0().text_color(rush.text).child(label))
        // No `truncate` here: the selects truncate their own label, and a popover body
        // rendered from inside would inherit the ellipsis.
        .child(div().min_w_0().text_color(rush.text_muted).child(value))
}

/// Work row (mock `.wk`): status mark, title over `textSubtle` meta, trailing chevron.
fn work_row(
    index: usize,
    last: bool,
    mark: WorkMark,
    title: String,
    meta: String,
    rush: RushTheme,
) -> gpui::Stateful<Div> {
    let row = h_flex()
        .id(("inspector-work", index))
        .w_full()
        .gap(px(10.0))
        .py(px(8.0))
        .px(px(INSPECTOR_ROW_PAD_X))
        .items_center();
    box_row_corners(row, index == 0, last)
        .cursor_pointer()
        .hover(|s| s.bg(rush.fill))
        .active(|s| s.bg(rush.selection))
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
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text)
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child(meta),
                ),
        )
        .child(
            Icon::new(KitIcon::ChevronRight)
                .size(px(16.0))
                .text_color(rush.icon),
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

fn is_main_id(id: &str) -> bool {
    id == "main"
}

/// Bot display name for a task assignee (`main` is Dino).
fn agent_display_name(agents: &[crate::models::AgentSummary], id: &str) -> String {
    if is_main_id(id) {
        return crate::models::agent_display_name(id, agents).to_owned();
    }
    agents
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Another bot".to_owned())
}
