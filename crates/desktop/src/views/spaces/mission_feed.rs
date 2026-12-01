//! The team feed a Space thread shows (Build and Research, as the web `BuildMissionFeed`):
//! the operator's bubbles, Dino's replies, numbered team posts, work items, the Result card,
//! open questions and the working line (docs/features/spaces.md, The thread).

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

use crate::models::space_build::{
    BuildAgentMessage, QuestionShape, StatusTone, TimelineEntry, bot_name, clock_time,
    operator_text, question_shape, question_values, work_items_done,
};
use crate::models::{AgentSummary, BotTask, ChatMessage, ChatRole, InputRequest};
use crate::theme::{
    BUBBLE_MAX_WIDTH, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY, field_control, ghost_button, primary_button, secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;

pub(crate) const THREAD_MAX_WIDTH: f32 = 660.0;

/// What a view keeps for its feed between frames.
#[derive(Default)]
pub(crate) struct FeedState {
    pub open_posts: HashSet<String>,
    pub answer_inputs: HashMap<String, Entity<InputState>>,
    pub scroll: ScrollHandle,
    pub len: usize,
}

/// A view that shows a feed: it owns the feed state and answers open questions.
pub(crate) trait FeedHost: Sized + 'static {
    fn feed_state(&mut self) -> &mut FeedState;
    fn answer(&mut self, request_id: String, values: Option<Value>, command: Option<String>, cx: &mut Context<Self>);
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
    /// The entry shown as the Result card, with its fact chips.
    pub result: Option<(usize, Vec<(String, StatusTone)>)>,
    pub loaded: bool,
    pub empty: &'static str,
}

pub(crate) fn tone_color(tone: StatusTone, rush: &RushTheme) -> Option<gpui::Hsla> {
    match tone {
        StatusTone::Idle => None,
        StatusTone::Running => Some(rush.accent),
        StatusTone::Waiting => Some(rush.attention),
        StatusTone::Done => Some(rush.success),
        StatusTone::Failed => Some(rush.danger),
    }
}

/// The feed rows, then `extra` (such as a live comparison), scrolled to the bottom when it grows.
pub(crate) fn render_feed<V: FeedHost>(
    view: &mut V,
    data: FeedData,
    extra: Vec<AnyElement>,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let FeedData { id, entries, agents, tasks, requests, working, result, loaded, empty } = data;
    let names: HashMap<String, String> = agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
    let now = chrono::Local::now();

    let feed_len = entries.len() + requests.len() + usize::from(working) + extra.len();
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
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            TimelineEntry::Chat(m) if m.role == ChatRole::User => rows.push(user_bubble(m, now, rush)),
            TimelineEntry::Chat(m) => match &result {
                Some((ix, facts)) if *ix == index => rows.push(result_card(id, m, facts, &agents, now, rush, cx)),
                _ => rows.push(dino_message(id, m, &agents, now, rush, cx)),
            },
            TimelineEntry::Post(p, n) => {
                rows.push(post_row(id, p, *n, open_posts.contains(&p.id), &names, &agents, rush, cx));
            }
        }
        if Some(index) == first_user && !tasks.is_empty() {
            rows.push(work_items(&tasks, &names, &agents, rush, cx));
        }
    }
    if first_user.is_none() && !tasks.is_empty() {
        rows.insert(0, work_items(&tasks, &names, &agents, rush, cx));
    }
    for (ix, request) in requests.iter().enumerate() {
        rows.push(question_card(view, id, request, ix == 0, rush, window, cx));
    }
    if working {
        rows.push(
            h_flex()
                .gap_2()
                .px_1()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(div().size(px(7.0)).rounded(RADIUS_PILL).bg(rush.accent))
                .child("The team is working…")
                .into_any_element(),
        );
    }
    rows.extend(extra);
    if rows.is_empty() {
        rows.push(
            div()
                .py_8()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(if loaded { empty } else { "Loading the thread…" })
                .into_any_element(),
        );
    }

    div()
        .id(SharedString::from(format!("{id}-feed")))
        .size_full()
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .child(
            v_flex()
                .w_full()
                .max_w(px(THREAD_MAX_WIDTH))
                .mx_auto()
                .px(px(24.0))
                .py(px(20.0))
                .gap_3()
                .children(rows),
        )
        .into_any_element()
}

pub(crate) fn question_card<V: FeedHost>(
    view: &mut V,
    prefix: &str,
    request: &InputRequest,
    primary: bool,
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
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text)
        .child(div().font_weight(FontWeight::MEDIUM).child(spec.title.clone()))
        .when_some(spec.description.clone(), |this, d| this.child(div().text_color(rush.text_muted).child(d)));
    let skip = {
        let id = id.clone();
        ghost_button(key("skip"))
            .label(spec.cancel_label.clone().unwrap_or_else(|| "Skip".to_owned()))
            .on_click(cx.listener(move |this, _, _, cx| this.answer(id.clone(), None, None, cx)))
    };
    match question_shape(request) {
        QuestionShape::Approval { command } => {
            let allow = question_values(request, "allow");
            let deny = question_values(request, "deny");
            let (id_a, id_d, cmd_a, cmd_d) = (id.clone(), id.clone(), command.clone(), command.clone());
            let allow_button = if primary { primary_button(key("allow")) } else { secondary_button(key("allow")) };
            card.child(
                div()
                    .p_2()
                    .rounded(RADIUS_MD)
                    .bg(rush.sunken)
                    .font_family(crate::fonts::MONO_FONT_FAMILY)
                    .text_size(TYPE_MICRO)
                    .child(command),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(allow_button.label("Allow").on_click(cx.listener(move |this, _, _, cx| {
                        this.answer(id_a.clone(), Some(allow.clone()), Some(cmd_a.clone()), cx)
                    })))
                    .child(ghost_button(key("deny")).label("Deny").on_click(cx.listener(move |this, _, _, cx| {
                        this.answer(id_d.clone(), Some(deny.clone()), Some(cmd_d.clone()), cx)
                    }))),
            )
            .into_any_element()
        }
        QuestionShape::Choice { options, .. } => {
            let buttons = options.into_iter().enumerate().map(|(ix, (label, value))| {
                let values = question_values(request, &value);
                let id = id.clone();
                secondary_button(key(&format!("opt-{ix}")))
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.answer(id.clone(), Some(values.clone()), None, cx)))
                    .into_any_element()
            });
            card.child(h_flex().flex_wrap().gap_2().children(buttons).child(skip)).into_any_element()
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
                                .label(spec.submit_label.clone().unwrap_or_else(|| "Send answer".to_owned()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let text = submit_input.read(cx).value().to_string();
                                    if text.trim().is_empty() {
                                        return;
                                    }
                                    let values = question_values(&req, text.trim());
                                    this.answer(req.request_id.clone(), Some(values), None, cx);
                                })),
                        )
                        .child(skip),
                )
                .into_any_element()
        }
    }
}

pub(crate) fn find_agent<'a>(agents: &'a [AgentSummary], id: &str) -> Option<&'a AgentSummary> {
    agents.iter().find(|a| a.id == id)
}

fn user_bubble(m: &ChatMessage, now: chrono::DateTime<chrono::Local>, rush: RushTheme) -> AnyElement {
    let time = m.created_at.as_deref().map(|t| clock_time(t, now));
    v_flex()
        .items_end()
        .gap_1()
        .child(
            div()
                .max_w(BUBBLE_MAX_WIDTH)
                .px_3()
                .py(px(7.0))
                .rounded(px(16.0))
                .bg(rush.user_bubble)
                .text_color(rush.on_user_bubble)
                .text_size(TYPE_BODY)
                .child(operator_text(&m.content).to_owned()),
        )
        .when_some(time, |this, t| {
            this.child(div().font_family(crate::fonts::MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_subtle).child(t))
        })
        .into_any_element()
}

fn speaker(
    id: &str,
    name: String,
    extra: Option<AnyElement>,
    time: Option<String>,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    h_flex()
        .gap_2()
        .items_center()
        .text_size(TYPE_SECONDARY)
        .child(render_bot_avatar(find_agent(agents, id), id, 20.0, cx))
        .child(div().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(name))
        .children(extra)
        .when_some(time, |this, t| {
            this.child(
                div().ml_auto().font_family(crate::fonts::MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_subtle).child(t),
            )
        })
        .into_any_element()
}

fn dino_message(
    prefix: &str,
    m: &ChatMessage,
    agents: &[AgentSummary],
    now: chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let time = m.created_at.as_deref().map(|t| clock_time(t, now));
    v_flex()
        .gap_1()
        .child(speaker("main", "Dino".to_owned(), None, time, agents, rush, cx))
        .child(
            div()
                .pl(px(28.0))
                .text_size(TYPE_BODY)
                .text_color(rush.text)
                .child(TextView::markdown(SharedString::from(format!("{prefix}-md-{}", m.id)), m.content.clone()).on_link_click(|href, _, _, cx| crate::views::links::open_message_link(href, cx))),
        )
        .into_any_element()
}

fn result_card(
    prefix: &str,
    m: &ChatMessage,
    facts: &[(String, StatusTone)],
    agents: &[AgentSummary],
    now: chrono::DateTime<chrono::Local>,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let time = m.created_at.as_deref().map(|t| clock_time(t, now));
    let tag = div().text_size(TYPE_MICRO).text_color(rush.text_muted).child("Result").into_any_element();
    v_flex()
        .p_3()
        .gap_2()
        .rounded(RADIUS_LG)
        .bg(rush.sunken)
        .child(speaker("main", "Dino".to_owned(), Some(tag), time, agents, rush, cx))
        .child(
            div()
                .text_size(TYPE_BODY)
                .text_color(rush.text)
                .child(TextView::markdown(SharedString::from(format!("{prefix}-result-{}", m.id)), m.content.clone()).on_link_click(|href, _, _, cx| crate::views::links::open_message_link(href, cx))),
        )
        .when(!facts.is_empty(), |this| {
            this.child(h_flex().flex_wrap().gap_1p5().children(facts.iter().map(|(label, tone)| {
                h_flex()
                    .h(px(24.0))
                    .px_2()
                    .gap_1p5()
                    .rounded(RADIUS_MD)
                    .bg(rush.canvas)
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .children(tone_color(*tone, &rush).map(|c| div().size(px(6.0)).rounded(RADIUS_PILL).bg(c)))
                    .child(label.clone())
                    .into_any_element()
            })))
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn post_row<V: FeedHost>(
    prefix: &str,
    p: &BuildAgentMessage,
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
        .child(render_bot_avatar(find_agent(agents, &p.from_agent), &p.from_agent, 20.0, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .text_size(TYPE_SECONDARY)
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(from))
                        .child(div().text_color(rush.text_subtle).child("→"))
                        .child(div().text_color(rush.text_muted).child(to))
                        .when(!p.kind.is_empty(), |this| {
                            this.child(
                                div()
                                    .px_1p5()
                                    .rounded(px(4.0))
                                    .bg(rush.fill)
                                    .font_family(crate::fonts::MONO_FONT_FAMILY)
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(p.kind.clone()),
                            )
                        })
                        .child(
                            div()
                                .ml_auto()
                                .font_family(crate::fonts::MONO_FONT_FAMILY)
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(format!("#{number}")),
                        ),
                )
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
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
            .text_size(TYPE_SECONDARY)
            .child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(match t.status.as_str() {
                "done" => rush.success,
                "blocked" => rush.danger,
                "in_progress" | "review" => rush.accent,
                _ => rush.border_strong,
            }))
            .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(t.title.clone()))
            .when_some(who, |this, id| {
                this.child(render_bot_avatar(find_agent(agents, &id), &id, 16.0, cx))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(bot_name(&id, names)))
            })
            .child(div().w(px(72.0)).text_size(TYPE_MICRO).text_color(rush.text_subtle).child(crate::models::task_status_label(&t.status)))
            .into_any_element()
    });
    v_flex()
        .rounded(RADIUS_LG)
        .bg(rush.sunken)
        .py_1()
        .child(
            h_flex()
                .h(px(28.0))
                .px_3()
                .gap_2()
                .text_size(TYPE_MICRO)
                .child(div().text_color(rush.text_muted).child("Work items"))
                .child(div().text_color(rush.text_subtle).child(format!("{done} of {} done", tasks.len()))),
        )
        .children(rows)
        .into_any_element()
}
