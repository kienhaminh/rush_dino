//! The team feed a file window shows: the user's bubbles, Dino's replies, numbered team
//! posts, work items, open questions and the working line.

use std::collections::{HashMap, HashSet};

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    h_flex,
    input::{Input, InputState},
    text::TextView,
    v_flex,
};
use serde_json::Value;

use crate::models::TeamPost;
use crate::models::team_thread::{
    QuestionShape, TimelineEntry, bot_name, clock_time, operator_text, question_shape,
    question_values, work_items_done,
};
use crate::models::{AgentSummary, BotTask, ChatMessage, ChatRole, InputRequest};
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, field_control,
    ghost_button, secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::message_row::{
    MessageAuthor, SlackMessageRow, bot_message_avatar, copy_action_button, message_divider,
    operator_avatar, should_group_consecutive,
};

pub(crate) const TEAM_INSET: gpui::Pixels = px(14.0);

/// What a view keeps for its feed between frames.
#[derive(Default)]
pub(crate) struct FeedState {
    pub open_posts: HashSet<String>,
    pub answer_inputs: HashMap<String, Entity<InputState>>,
    pub scroll: ScrollHandle,
    pub len: usize,
}

/// A view that shows a feed: it owns the feed state and answers open questions.
pub(crate) trait FeedHost:
    crate::views::chat::client_request::ClientRequestHost + Sized + 'static
{
    fn feed_state(&mut self) -> &mut FeedState;
    fn answer(&mut self, request_id: String, values: Option<Value>, cx: &mut Context<Self>);
    fn handle_link(&mut self, href: &str, cx: &mut Context<Self>) {
        crate::views::links::open_message_link(href, cx);
    }
}

/// What one frame of the feed shows.
pub(crate) struct FeedData {
    /// Element id prefix, unique per page.
    pub id: &'static str,
    pub entries: Vec<TimelineEntry>,
    pub agents: Vec<AgentSummary>,
    pub tasks: Vec<BotTask>,
    pub requests: Vec<InputRequest>,
    pub working: bool,
    pub loaded: bool,
    pub empty: String,
}

/// The feed rows, scrolled to the bottom when they grow.
pub(crate) fn render_feed<V: FeedHost>(
    view: &mut V,
    data: FeedData,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let FeedData {
        id,
        entries,
        agents,
        tasks,
        requests,
        working,
        loaded,
        empty,
    } = data;
    let names: HashMap<String, String> = agents
        .iter()
        .map(|a| (a.id.clone(), a.name.clone()))
        .collect();
    let now = chrono::Local::now();

    let feed_len = entries.len() + requests.len() + usize::from(working);
    let state = view.feed_state();
    if feed_len != state.len {
        state.len = feed_len;
        state.scroll.scroll_to_bottom();
    }
    let open_posts = state.open_posts.clone();
    let scroll = state.scroll.clone();

    let first_user = entries
        .iter()
        .position(|e| matches!(e, TimelineEntry::Chat(m) if m.role == ChatRole::User));
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut prev_sender: Option<&'static str> = None;
    let mut prev_created_at: Option<&str> = None;
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            TimelineEntry::Chat(m) if m.role == ChatRole::User => {
                let compact = should_group_consecutive(
                    prev_sender == Some("operator"),
                    prev_created_at,
                    m.created_at.as_deref(),
                );
                let row = user_message(id, index, m, compact, now, rush, cx);
                if !compact && !rows.is_empty() {
                    if prev_sender.is_some() {
                        rows.push(
                            div()
                                .w_full()
                                .py(px(3.0))
                                .child(message_divider(rush))
                                .into_any_element(),
                        );
                        rows.push(row);
                    } else {
                        rows.push(div().w_full().pt_1p5().child(row).into_any_element());
                    }
                } else {
                    rows.push(row);
                }
                prev_sender = Some("operator");
                prev_created_at = m.created_at.as_deref();
            }
            TimelineEntry::Chat(m) => {
                let compact = should_group_consecutive(
                    prev_sender == Some("dino"),
                    prev_created_at,
                    m.created_at.as_deref(),
                );
                let row = dino_message(id, index, m, compact, &agents, now, rush, cx);
                if !compact && !rows.is_empty() {
                    if prev_sender.is_some() {
                        rows.push(
                            div()
                                .w_full()
                                .py(px(3.0))
                                .child(message_divider(rush))
                                .into_any_element(),
                        );
                        rows.push(row);
                    } else {
                        rows.push(div().w_full().pt_1p5().child(row).into_any_element());
                    }
                } else {
                    rows.push(row);
                }
                prev_sender = Some("dino");
                prev_created_at = m.created_at.as_deref();
            }
            TimelineEntry::Post(p, n) => {
                let row = post_row(
                    id,
                    p,
                    *n,
                    open_posts.contains(&p.id),
                    &names,
                    &agents,
                    rush,
                    cx,
                );
                if !rows.is_empty() {
                    rows.push(div().w_full().pt_1p5().child(row).into_any_element());
                } else {
                    rows.push(row);
                }
                prev_sender = None;
                prev_created_at = None;
            }
        }
        if Some(index) == first_user && !tasks.is_empty() {
            rows.push(
                div()
                    .w_full()
                    .py_1()
                    .child(work_items(&tasks, &names, &agents, rush, cx))
                    .into_any_element(),
            );
            prev_sender = None;
            prev_created_at = None;
        }
    }
    if first_user.is_none() && !tasks.is_empty() {
        rows.insert(0, work_items(&tasks, &names, &agents, rush, cx));
    }
    for request in &requests {
        if let Some(task) = &request.computer {
            rows.push(crate::views::chat::client_request::render_client_request(
                view, request, task, true, rush, cx,
            ));
        } else {
            rows.push(question_card(view, id, request, rush, window, cx));
        }
    }
    if working {
        rows.push(
            h_flex()
                .gap_2()
                .px_1()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(div().size(px(7.0)).rounded(RADIUS_PILL).bg(rush.accent))
                .child("The team is working…")
                .into_any_element(),
        );
    }
    if rows.is_empty() {
        rows.push(
            div()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(if loaded {
                    empty
                } else {
                    "Loading the thread…".to_owned()
                })
                .into_any_element(),
        );
    }

    div()
        .id(SharedString::from(format!("{id}-feed")))
        .size_full()
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .child(v_flex().w_full().p(TEAM_INSET).gap(px(2.0)).children(rows))
        .into_any_element()
}

fn question_card<V: FeedHost>(
    view: &mut V,
    prefix: &str,
    request: &InputRequest,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let spec = &request.payload.spec;
    let id = request.request_id.clone();
    let key = |what: &str| SharedString::from(format!("{prefix}-q-{what}-{id}"));
    let card = v_flex()
        .p_4()
        .gap_3()
        .rounded(RADIUS_LG)
        .bg(rush.attention_surface)
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text)
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .child(spec.title.clone()),
        )
        .when_some(spec.description.clone(), |this, d| {
            this.child(div().text_color(rush.text_muted).child(d))
        });
    let skip = {
        let id = id.clone();
        ghost_button(key("skip"))
            .label(
                spec.cancel_label
                    .clone()
                    .unwrap_or_else(|| "Skip".to_owned()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.answer(id.clone(), None, cx)))
    };
    match question_shape(request) {
        QuestionShape::Choice { options, .. } => {
            let buttons = options.into_iter().enumerate().map(|(ix, (label, value))| {
                let values = question_values(request, &value);
                let id = id.clone();
                secondary_button(key(&format!("opt-{ix}")))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.answer(id.clone(), Some(values.clone()), cx)
                    }))
                    .into_any_element()
            });
            card.child(h_flex().flex_wrap().gap_2().children(buttons).child(skip))
                .into_any_element()
        }
        QuestionShape::Text { label, .. } => {
            let input = view
                .feed_state()
                .answer_inputs
                .entry(id.clone())
                .or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder(label)))
                .clone();
            let req = request.clone();
            let submit_input = input.clone();
            card.child(field_control(Input::new(&input)))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            secondary_button(key("send"))
                                .label(
                                    spec.submit_label
                                        .clone()
                                        .unwrap_or_else(|| "Send answer".to_owned()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let text = submit_input.read(cx).value().to_string();
                                    if text.trim().is_empty() {
                                        return;
                                    }
                                    let values = question_values(&req, text.trim());
                                    this.answer(req.request_id.clone(), Some(values), cx);
                                })),
                        )
                        .child(skip),
                )
                .into_any_element()
        }
    }
}

fn find_agent<'a>(agents: &'a [AgentSummary], id: &str) -> Option<&'a AgentSummary> {
    agents.iter().find(|a| a.id == id)
}

fn user_message(
    prefix: &str,
    index: usize,
    m: &ChatMessage,
    compact: bool,
    now: chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let row_id = if m.id.is_empty() {
        format!("{prefix}-user-{index}")
    } else {
        format!("{prefix}-user-{}", m.id)
    };
    let plain = crate::models::spaces::tags_as_text(operator_text(&m.content));
    let body = crate::content_render::markdown::render_selectable_operator_text(
        SharedString::from(format!("{row_id}-text")),
        &plain,
        rush,
    );
    let mut actions = Vec::new();
    if !plain.trim().is_empty() {
        actions.push(copy_action_button(
            SharedString::from(format!("{row_id}-copy")),
            plain.into_owned(),
        ));
    }
    SlackMessageRow::new(
        SharedString::from(row_id),
        MessageAuthor {
            avatar: operator_avatar(rush, cx),
            name: "You".into(),
            name_muted: false,
            badge: None,
        },
        body,
        rush,
    )
    .compact(compact)
    .timestamp(
        m.created_at
            .as_deref()
            .map(|t| SharedString::from(clock_time(t, now))),
    )
    .actions(actions)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn dino_message<V: FeedHost>(
    prefix: &str,
    index: usize,
    m: &ChatMessage,
    compact: bool,
    agents: &[AgentSummary],
    now: chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let row_id = if m.id.is_empty() {
        format!("{prefix}-dino-{index}")
    } else {
        format!("{prefix}-dino-{}", m.id)
    };
    let main_agent = find_agent(agents, "main").or_else(|| agents.iter().find(|a| a.is_main()));
    let main_id = main_agent.map(|a| a.id.as_str()).unwrap_or("main");
    let main_name = crate::models::agent_display_name(main_id, agents).to_owned();
    let host = cx.entity().downgrade();
    let body = div()
        .w_full()
        .min_w_0()
        .prose_size(TYPE_BODY)
        .text_color(rush.text)
        .child(
            TextView::markdown(
                SharedString::from(format!("{row_id}-md")),
                m.content.clone(),
            )
            .selectable(true)
            .on_link_click(move |href, _, _, cx| {
                let href = href.to_string();
                let _ = host.update(cx, |view, cx| view.handle_link(&href, cx));
            }),
        )
        .into_any_element();
    let mut actions = Vec::new();
    if !m.content.trim().is_empty() {
        actions.push(copy_action_button(
            SharedString::from(format!("{row_id}-copy")),
            m.content.clone(),
        ));
    }
    SlackMessageRow::new(
        SharedString::from(row_id),
        MessageAuthor {
            avatar: bot_message_avatar(main_agent, main_id, cx),
            name: main_name.into(),
            name_muted: false,
            badge: None,
        },
        body,
        rush,
    )
    .compact(compact)
    .timestamp(
        m.created_at
            .as_deref()
            .map(|t| SharedString::from(clock_time(t, now))),
    )
    .actions(actions)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn post_row<V: FeedHost>(
    prefix: &str,
    p: &TeamPost,
    number: usize,
    open: bool,
    names: &HashMap<String, String>,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let from = bot_name(&p.from_agent, names);
    let to = bot_name(&p.to_agent, names);
    let id = p.id.clone();
    h_flex()
        .id(ElementId::Name(format!("{prefix}-post-{}", p.id).into()))
        .items_start()
        .gap_2p5()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            let posts = &mut this.feed_state().open_posts;
            if !posts.remove(&id) {
                posts.insert(id.clone());
            }
            cx.notify();
        }))
        .child(render_bot_avatar(
            find_agent(agents, &p.from_agent),
            &p.from_agent,
            22.0,
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .type_size(TYPE_SECONDARY)
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(from),
                        )
                        .child(div().text_color(rush.text_subtle).child("→"))
                        .child(div().text_color(rush.text_muted).child(to))
                        .when(!p.kind.is_empty(), |this| {
                            this.child(
                                div()
                                    .px_1p5()
                                    .rounded(crate::theme::RADIUS_SM)
                                    .bg(rush.fill)
                                    .font_family(crate::fonts::MONO_FONT_FAMILY)
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(crate::views::chat::presence::humanize_tool(&p.kind)),
                            )
                        })
                        .child(
                            div()
                                .ml_auto()
                                .font_family(crate::fonts::MONO_FONT_FAMILY)
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(format!("#{number}")),
                        ),
                )
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .when(!open, |this| this.line_clamp(2).text_ellipsis())
                        .child(p.content.clone()),
                ),
        )
        .into_any_element()
}

fn work_items(
    tasks: &[BotTask],
    names: &HashMap<String, String>,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let done = work_items_done(tasks);
    let rows = tasks.iter().map(|t| {
        let who = t.assigned_agent.clone();
        h_flex()
            .h(px(30.0))
            .px_3()
            .gap_2()
            .type_size(TYPE_SECONDARY)
            .child(
                div()
                    .size(px(6.0))
                    .rounded(RADIUS_PILL)
                    .bg(match t.board_stage() {
                        "completed" => rush.success,
                        "needs_you" => rush.attention,
                        "in_progress" => rush.accent,
                        _ => rush.border_strong,
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text)
                    .child(t.title.clone()),
            )
            .when_some(who, |this, id| {
                this.child(render_bot_avatar(find_agent(agents, &id), &id, 16.0, cx))
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(bot_name(&id, names)),
                    )
            })
            .child(
                div()
                    .w(px(72.0))
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(crate::models::task_status_label(t.board_stage())),
            )
            .into_any_element()
    });
    v_flex()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .py_1()
        .child(
            h_flex()
                .h(px(28.0))
                .px_3()
                .gap_2()
                .type_size(TYPE_MICRO)
                .child(div().text_color(rush.text_muted).child("Work items"))
                .child(
                    div()
                        .text_color(rush.text_subtle)
                        .child(format!("{done} of {} done", tasks.len())),
                ),
        )
        .children(rows)
        .into_any_element()
}
