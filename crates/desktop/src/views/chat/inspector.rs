use gpui::{
    Anchor, AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::Popover,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{
    AgentSetupPatch, AgentSummary, ConversationRun, DEFAULT_EFFORT, WorkMark, WorkTarget,
    effort_label, effort_options, task_status_label, telegram_summary, work_items,
};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, ghost_button, icon_button, section_label,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::model_picker::ModelPicker;
use crate::views::chat::view::ChatView;

/// Right `300px` bot info column (mock Home `.ins`): avatar and name, Work, Suggested,
/// Communication and Setup.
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
        .find(|a| a.id == active_bot_id)
        .cloned();

    let bot_name = agent.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| {
        if active_bot_id == "main" {
            "Dino".to_owned()
        } else {
            active_bot_id.clone()
        }
    });
    let space_tag = agent.as_ref().and_then(|a| {
        a.space_id.as_ref().map(|sid| {
            if a.space_lead {
                format!("Space Lead · {}", space_display_name(sid))
            } else {
                space_display_name(sid)
            }
        })
    });

    let work = work_items(&app_state.bot_tasks, &app_state.attention_items, &active_bot_id);
    let work_total = work.len();
    let work_visible = view.work_visible();
    let work_rows: Vec<AnyElement> = work
        .into_iter()
        .take(work_visible)
        .enumerate()
        .map(|(index, item)| {
            let meta = match &item.target {
                WorkTarget::Attention => "Waiting on you".to_owned(),
                WorkTarget::Task {
                    assigned_agent,
                    status,
                } => {
                    if is_main_id(&active_bot_id) {
                        match assigned_agent.as_deref() {
                            Some(id) => agent_display_name(&app_state.agents, id),
                            None => "Unassigned".to_owned(),
                        }
                    } else {
                        task_status_label(status).to_owned()
                    }
                }
            };
            // A task opens its Board drawer; an attention item is no task, so just the Board.
            let task_id = matches!(item.target, WorkTarget::Task { .. }).then(|| item.id.clone());
            work_row(index, item.mark, item.title, meta, rush)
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
        Some("No work to show.".to_owned())
    } else {
        Some("Loading work…".to_owned())
    };
    let (telegram_line, telegram_action) =
        telegram_summary(app_state.telegram_status.get(&active_bot_id), &bot_name);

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
            .w(px(INSPECTOR_WIDTH))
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
                    // The panel's blank top drags the window (the close control floats over
                    // it); it scrolls away with the panel. 20 + the 16px gap keeps the avatar
                    // where the panel's top padding put it.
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
                            .pb_1()
                            .child(render_bot_avatar(agent.as_ref(), &active_bot_id, 56.0, cx))
                            .child(
                                div()
                                    .text_size(TYPE_HEADLINE)
                                    .line_height(px(22.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(bot_name.clone()),
                            )
                            .when_some(space_tag, |this, tag| {
                                this.child(
                                    div()
                                        .text_size(TYPE_SECONDARY)
                                        .line_height(px(18.0))
                                        .text_color(rush.text_subtle)
                                        .child(tag),
                                )
                            }),
                    )
                    .child(inspector_section(
                        "Work",
                        inspector_box(Vec::<AnyElement>::new(), rush)
                            .children(work_rows)
                            .when_some(work_status, |this, text| {
                                this.child(
                                    h_flex()
                                        .h(px(INSPECTOR_ROW_HEIGHT))
                                        .px_2()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text_muted)
                                        .child(text),
                                )
                            })
                            .when(work_total > work_visible, |this| {
                                this.child(
                                    h_flex()
                                        .id("inspector-work-more")
                                        .w_full()
                                        .h(px(32.0))
                                        .justify_center()
                                        .items_center()
                                        .rounded(RADIUS_MD)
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
                                .tooltip(move |window, cx| {
                                    gpui_component::tooltip::Tooltip::new(format!(
                                        "{telegram_action} Telegram"
                                    ))
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    crate::views::telegram::open_telegram_dialog(
                                        this.app_state().clone(),
                                        bot_id.clone(),
                                        bot_name.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    // 28px `fill` icon tile (mock `.ci`).
                                    div()
                                        .size(px(28.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(RADIUS_MD)
                                        .bg(rush.fill)
                                        .child(
                                            Icon::new(KitIcon::Send)
                                                .size(px(16.0))
                                                .text_color(rush.icon),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(TYPE_SECONDARY)
                                                .line_height(px(18.0))
                                                .text_color(rush.text)
                                                .truncate()
                                                .child("Telegram"),
                                        )
                                        .child(
                                            div()
                                                .text_size(TYPE_MICRO)
                                                .line_height(px(16.0))
                                                .text_color(rush.text_subtle)
                                                .truncate()
                                                .child(telegram_line),
                                        ),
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
                    .child(inspector_section(
                        "Setup",
                        inspector_box(setup_rows, rush),
                        rush,
                    ))
                    // Developer mode, Dino only (web `BotPanelDeveloper`).
                    .when(developer_mode && is_main_id(&active_bot_id), |this| {
                        this.child(inspector_section("Developer", view.dev_panel().clone(), rush))
                    })
            )
            .child(
                // Round close control floating top-right: `canvas` with a `hair` ring (mock `.ins .x`).
                // Centred on the page header row (46px): top = (46 - 28) / 2.
                div().absolute().top(px(9.0)).right(px(22.0)).child(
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

/// Inspector column width (mock `.ins`, web Bot Info panel).
const INSPECTOR_WIDTH: f32 = 300.0;
/// Inspector box corner radius (mock `.box`).
const INSPECTOR_BOX_RADIUS: f32 = 10.0;
/// Row height inside an inspector box (mock `.kv2` / `.sg`).
const INSPECTOR_ROW_HEIGHT: f32 = 36.0;

/// Section label (13/18 `textSubtle`, 2px inset) above its body, 6px apart.
fn inspector_section(label: &'static str, body: impl IntoElement, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1p5()
        .child(section_label(label, &rush).px(px(2.0)))
        .child(body)
        .into_any_element()
}

/// Inspector box: rows on `canvas` inside a 1px `hair` ring, 10px corners and a 4px inset
/// (ring included); rows are separated by space and their own `md` hover fill, not
/// dividers (mock `.box`, a DESIGN_RULES exception).
fn inspector_box(rows: impl IntoIterator<Item = AnyElement>, rush: RushTheme) -> Div {
    v_flex()
        .w_full()
        .p(px(3.0))
        .rounded(px(INSPECTOR_BOX_RADIUS))
        .border_1()
        .border_color(rush.hair)
        .bg(rush.canvas)
        .children(rows)
}

/// "Suggested" shortcuts with a Hide/Show toggle (mock `.sg`): the bot's routines dialog and
/// the Board.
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
    let row = |id: &'static str, icon: KitIcon, label: &'static str, routines: bool| {
        let bot_id = bot_id.to_owned();
        let bot_name = bot_name.to_owned();
        h_flex()
            .id(id)
            .w_full()
            .h(px(INSPECTOR_ROW_HEIGHT))
            .px_2()
            .gap(px(10.0))
            .items_center()
            .rounded(RADIUS_MD)
            .cursor_pointer()
            .text_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .hover(|s| s.bg(rush.fill))
            .active(|s| s.bg(rush.selection))
            .on_click(cx.listener(move |this, _, window, cx| {
                if routines {
                    crate::views::routines::open_routines_dialog(
                        this.app_state().clone(),
                        bot_id.clone(),
                        bot_name.clone(),
                        window,
                        cx,
                    );
                } else {
                    this.app_state()
                        .update(cx, |s, cx| s.open_board_task(None, cx));
                }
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
                [
                    row("inspector-suggest-routine", KitIcon::Clock, "Create a routine", true),
                    row("inspector-suggest-board", KitIcon::Columns3, "Add to Board", false),
                ],
                rush,
            ))
        })
        .into_any_element()
}

/// Setup rows (web `BotModelSettings`): `Model` and reasoning `Effort` selects that open a
/// popup menu and save on pick; a Space-owned bot shows them read-only with a notice, and
/// Dino's are locked while its turn runs.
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
                .px_2()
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
    let effort = non_empty(&agent.effort);
    let catalog = active_profile
        .as_ref()
        .and_then(|id| state.provider_models.get(id));
    let (efforts, effort_unsupported) = effort_options(
        catalog.map(Vec::as_slice),
        model.as_deref().or(resolved.as_deref()),
        effort.as_deref(),
    );
    let model_label = match &model {
        Some(id) => catalog
            .and_then(|models| models.iter().find(|m| &m.id == id))
            .map(|m| m.label().to_owned())
            .unwrap_or_else(|| id.clone()),
        None => match &resolved {
            Some(r) => format!("Auto ({r})"),
            None => "Auto".to_owned(),
        },
    };
    let current_effort = if effort_unsupported {
        "Not supported"
    } else {
        effort_label(effort.as_deref().unwrap_or(DEFAULT_EFFORT))
    };
    let turn_running = agent_id == "main"
        && state
            .conversation_state
            .as_ref()
            .and_then(|c| c.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);
    let space_owner = non_empty(&agent.space_owner);
    let locked = space_owner.is_some() || turn_running || state.setup_saving.is_some();

    // Model: the shared two-column picker popover (web `ModelPicker`).
    let model_menu = {
        let picker = picker.clone();
        let open = picker.read(cx).is_open() && !locked;
        Popover::new("inspector-setup-model-popover")
            .anchor(Anchor::TopRight)
            .open(open)
            .on_open_change({
                let picker = picker.clone();
                move |open, window, cx| {
                    picker.update(cx, |p, cx| p.set_open(*open, window, cx));
                }
            })
            .trigger(setup_select("inspector-setup-model", model_label, locked, rush))
            .content(move |_, _, _| picker.clone())
    };

    let effort_menu = {
        let app_state = app_state.clone();
        let agent_id = agent_id.to_owned();
        let selected = effort.clone().unwrap_or_else(|| DEFAULT_EFFORT.to_owned());
        setup_select(
            "inspector-setup-effort",
            current_effort.to_owned(),
            locked || effort_unsupported,
            rush,
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            efforts.iter().fold(menu.min_w(px(160.0)), |menu, value| {
                let app_state = app_state.clone();
                let agent_id = agent_id.clone();
                let value_owned = value.clone();
                menu.item(
                    PopupMenuItem::new(effort_label(value))
                        .checked(*value == selected)
                        .on_click(move |_, _, cx| {
                            let patch = AgentSetupPatch::effort(&agent_id, &value_owned);
                            app_state.update(cx, |s, cx| s.update_bot_setup(patch, cx));
                        }),
                )
            })
        })
    };

    let mut rows = vec![
        setup_row("Model", model_menu, rush).into_any_element(),
        setup_row("Effort", effort_menu, rush).into_any_element(),
    ];
    if turn_running {
        rows.push(setup_note("Finish the current turn to change setup.", rush));
    }
    if let Some(owner) = space_owner {
        rows.push(setup_note(format!("Managed by the {owner} Space."), rush));
    }
    rows
}

/// Borderless select trigger (web `SelectTrigger` ghost, `sm`): value, then a chevron.
fn setup_select(
    id: &'static str,
    value: String,
    disabled: bool,
    rush: RushTheme,
) -> gpui_component::button::Button {
    ghost_button(id)
        .disabled(disabled)
        .child(
            h_flex()
                .max_w(px(176.0))
                .gap_1()
                .items_center()
                .text_color(rush.text_muted)
                .child(div().min_w_0().truncate().child(value))
                .child(
                    Icon::new(IconName::ChevronDown)
                        .size(px(12.0))
                        .text_color(rush.icon),
                ),
        )
}

fn setup_note(text: impl Into<gpui::SharedString>, rush: RushTheme) -> AnyElement {
    div()
        .p_2()
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

/// 36px label/value row: label `text`, value `textMuted`, 13px.
fn setup_row(label: &'static str, value: impl IntoElement, rush: RushTheme) -> Div {
    h_flex()
        .w_full()
        .h(px(INSPECTOR_ROW_HEIGHT))
        .pl_2()
        .pr_1()
        .gap_2()
        .items_center()
        .justify_between()
        .rounded(RADIUS_MD)
        .text_size(TYPE_SECONDARY)
        .child(div().flex_shrink_0().text_color(rush.text).child(label))
        // No `truncate` here: the selects truncate their own label, and a popover body
        // rendered from inside would inherit the ellipsis.
        .child(div().min_w_0().text_color(rush.text_muted).child(value))
}

/// Work row (mock `.wk`): status mark, title over `textSubtle` meta, trailing chevron.
fn work_row(
    index: usize,
    mark: WorkMark,
    title: String,
    meta: String,
    rush: RushTheme,
) -> gpui::Stateful<Div> {
    h_flex()
        .id(("inspector-work", index))
        .w_full()
        .gap(px(10.0))
        .py(px(6.0))
        .px_2()
        .items_center()
        .rounded(RADIUS_MD)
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

/// Running: spinner; waiting: `attentionFill` dot; done: `successFill` check (mock `.st`).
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
        WorkMark::Done => div()
            .size(px(14.0))
            .rounded(RADIUS_PILL)
            .bg(rush.success_fill)
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(IconName::Check).size(px(10.0)).text_color(rush.on_accent))
            .into_any_element(),
    }
}

fn is_main_id(id: &str) -> bool {
    id == "main"
}

/// Bot display name for a task assignee (`main` is Dino; unknown ids read as "Unassigned").
fn agent_display_name(agents: &[crate::models::AgentSummary], id: &str) -> String {
    if is_main_id(id) {
        return "Dino".to_owned();
    }
    agents
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Another bot".to_owned())
}

/// Readable Space name from its slug id (`build-squad` -> `Build squad`).
fn space_display_name(space_id: &str) -> String {
    capitalize_word(&space_id.replace(['-', '_'], " "))
}

fn capitalize_word(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
