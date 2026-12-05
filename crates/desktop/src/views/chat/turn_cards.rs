use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, div, prelude::FluentBuilder as _, px, relative, rems,
};
use gpui_component::{
    Icon, IconName, Sizable as _,
    clipboard::Clipboard,
    h_flex,
    highlighter::HighlightTheme,
    text::{TextView, TextViewStyle},
    tooltip::Tooltip,
    v_flex,
};

use crate::fonts::{MONO_FONT_FAMILY, mono_font};
use crate::models::ConversationRun;
use crate::theme::{
    BUBBLE_MAX_SHARE, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY, ghost_button, icon_button,
};
use crate::views::chat::avatar::{
    STACK_OVERLAP_SHARE, render_bot_avatar, render_stacked_bot_avatar,
};
use crate::views::chat::transcript::RenderedReply;
use crate::views::chat::view::ChatView;

const VISIBLE_NOTE_BOTS: usize = 3;

pub fn render_direct_operator_message(
    content: SharedString,
    status_footer: Option<SharedString>,
    add_top_gap: bool,
    rush: RushTheme,
) -> AnyElement {
    v_flex()
        .w_full()
        .items_end()
        .gap_1()
        .when(add_top_gap, |this| this.pt_1p5())
        .child(
            div()
                .max_w(relative(BUBBLE_MAX_SHARE))
                .px_4()
                .py_2()
                .rounded(RADIUS_LG)
                .bg(rush.user_bubble)
                .text_color(rush.on_user_bubble)
                .text_size(TYPE_BODY)
                .line_height(relative(1.5))
                .child(content),
        )
        .when_some(status_footer, |this, footer| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(footer),
            )
        })
        .into_any_element()
}

fn render_assistant_markdown_bubble(
    element_id: SharedString,
    copy_prefix: SharedString,
    markdown: SharedString,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    div()
        .max_w(relative(BUBBLE_MAX_SHARE))
        .px_4()
        .py_3()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .text_color(rush.text)
        .text_size(TYPE_BODY)
        .line_height(relative(1.5))
        .child(
            TextView::markdown(element_id, markdown)
                .on_link_click(|href, _, _, cx| crate::views::links::open_message_link(href, cx))
                .selectable(true)
                .style(md_style)
                .code_block_actions(move |block, _, _| {
                    let code = block.code();
                    let lang = block.lang();
                    let copy_id = format!("{copy_prefix}-{}", code.len());
                    h_flex()
                        .items_center()
                        .gap_1()
                        .when_some(lang.filter(|l| !l.is_empty()), |this, l| {
                            this.child(
                                div()
                                    .font(mono_font(gpui::FontWeight::NORMAL))
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(l),
                            )
                        })
                        .child(Clipboard::new(copy_id).value(code).tooltip("Copy code"))
                }),
        )
        .into_any_element()
}

pub fn render_direct_bot_reply(
    element_id: SharedString,
    copy_prefix: SharedString,
    content: SharedString,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    v_flex()
        .w_full()
        .items_start()
        .pt_1()
        .child(render_assistant_markdown_bubble(
            element_id,
            copy_prefix,
            content,
            rush,
            md_style,
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_agent_turn(
    replies: &[RenderedReply],
    allow_retry: bool,
    retry_element_id: SharedString,
    last_user_prompt: Option<&SharedString>,
    trace_id: Option<&str>,
    trace_element_id: Option<SharedString>,
    md_style: TextViewStyle,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    if replies.is_empty() && !allow_retry && trace_id.is_none() {
        return div().into_any_element();
    }

    v_flex()
        .w_full()
        .items_start()
        .gap_1p5()
        .pt_1()
        .children(replies.iter().map(|reply| {
            render_assistant_markdown_bubble(
                reply.element_id.clone(),
                reply.copy_prefix.clone(),
                reply.markdown.clone(),
                rush,
                md_style.clone(),
            )
        }))
        .when_some(trace_id.zip(trace_element_id), |this, (trace_id, trace_el_id)| {
            this.child(trace_button_id(trace_el_id, trace_id.to_owned(), cx))
        })
        .when(allow_retry, |this| {
            if let Some(prompt) = last_user_prompt.cloned() {
                this.child(
                    ghost_button(retry_element_id)
                        .icon(IconName::RotateCw)
                        .label("Retry")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send_text(prompt.to_string(), cx);
                        })),
                )
            } else {
                this
            }
        })
        .into_any_element()
}

fn note_bot_identity<'a>(
    id: &'a str,
    agents: &'a [crate::models::AgentSummary],
) -> (Option<&'a crate::models::AgentSummary>, String, Option<&'a str>) {
    let agent = agents.iter().find(|a| a.id == id);
    let name = if id == "main" {
        "Dino".to_owned()
    } else {
        agent
            .map(|a| a.name.trim())
            .filter(|n| !n.is_empty())
            .unwrap_or(id)
            .to_owned()
    };
    let role = if id == "main" {
        Some("Main")
    } else {
        agent
            .and_then(|a| a.team_role.as_deref())
            .map(str::trim)
            .filter(|r| !r.is_empty())
    };
    (agent, name, role)
}

pub fn render_agent_message_note(
    note_id: &str,
    target_agent_ids: &[String],
    agents: &[crate::models::AgentSummary],
    prefix: &str,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let shown = &target_agent_ids[..target_agent_ids.len().min(VISIBLE_NOTE_BOTS)];
    let hidden = target_agent_ids.len().saturating_sub(shown.len());
    let compact = target_agent_ids.len() >= VISIBLE_NOTE_BOTS;

    // Reads as one sentence: word gaps stay near a space's width, pills included.
    let mut row = h_flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(rush.text_subtle)
        .child(prefix.to_owned());

    // Three or more bots stack with no disc behind them: each overlaps the one before and
    // cuts a gap shaped like itself into it. Their names show on hover.
    if compact {
        const STACK_AVATAR: f32 = 18.0;
        let mut stack = h_flex().items_center();
        for (ix, id) in shown.iter().enumerate() {
            let (agent, name, role) = note_bot_identity(id, agents);
            let label = SharedString::from(match role {
                Some(r) => format!("{name} · {r}"),
                None => name,
            });
            let avatar_el = render_stacked_bot_avatar(agent, id, STACK_AVATAR, rush.canvas, cx);
            let target_id = id.clone();
            stack = stack.child(
                div()
                    .id(SharedString::from(format!(
                        "agent-note-{note_id}-compact-{ix}-{id}"
                    )))
                    .when(ix > 0, |this| this.ml(px(-STACK_AVATAR * STACK_OVERLAP_SHARE)))
                    .flex()
                    .cursor_pointer()
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_bot(target_id.clone(), cx);
                    }))
                    .child(avatar_el),
            );
        }
        row = row.child(stack);
    } else {
        for (ix, id) in shown.iter().enumerate() {
            if ix > 0 {
                row = row.child("and");
            }
            let (agent, name, role) = note_bot_identity(id, agents);
            let label = match role {
                Some(r) => format!("{name} · {r}"),
                None => name,
            };
            let avatar_el = render_bot_avatar(agent, id, 16.0, cx);
            let target_id = id.clone();
            row = row.child(
                h_flex()
                    .id(SharedString::from(format!(
                        "agent-note-{note_id}-pill-{ix}-{id}"
                    )))
                    .h(px(22.0))
                    .items_center()
                    .gap_1()
                    .rounded(RADIUS_PILL)
                    .pl(px(2.0))
                    .pr(px(4.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(rush.fill).text_color(rush.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_bot(target_id.clone(), cx);
                    }))
                    .child(avatar_el)
                    .child(label),
            );
        }
    }

    if hidden > 0 {
        row = row.child(format!("+{hidden}"));
    }

    h_flex()
        .w_full()
        .justify_center()
        .child(row)
        .into_any_element()
}

/// Developer mode: opens the message's trace (web `MessageTraceButton`).
pub fn trace_button_id(
    element_id: SharedString,
    trace_id: String,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    icon_button(element_id)
        .icon(IconName::Search)
        .xsmall()
        .tooltip("View message trace")
        .on_click(cx.listener(move |this, _, window, cx| {
            crate::views::chat::dev::open_trace(this.app_state().clone(), trace_id.clone(), window, cx);
        }))
        .into_any_element()
}

pub fn trace_button(key: &str, trace_id: String, cx: &mut Context<ChatView>) -> AnyElement {
    trace_button_id(SharedString::from(format!("trace-{key}")), trace_id, cx)
}

const TYPING_DOT_BASE_OPACITY: f32 = 0.35;
const TYPING_DOT_PEAK_BOOST: f32 = 0.60;
const TYPING_DOT_ACTIVE_WINDOW: f32 = 0.60;
const TYPING_DOT_STAGGER: f32 = 0.12;
const TYPING_DOT_PHASE_OFFSET: f32 = 0.30;

/// Opacity (`0.35..=0.95`) for dot `index` (`0..3`) at normalized cycle `phase` (`0.0..1.0`).
/// Offset so `phase == 0.0` (reduce motion / static frames) shows a gentle left-to-right fade,
/// and the wave travels left-to-right as `phase` advances.
pub fn typing_dot_opacity(phase: f32, index: usize) -> f32 {
    let local = (phase + TYPING_DOT_PHASE_OFFSET - index as f32 * TYPING_DOT_STAGGER).rem_euclid(1.0);
    if local < TYPING_DOT_ACTIVE_WINDOW {
        let pulse = (local / TYPING_DOT_ACTIVE_WINDOW * std::f32::consts::PI).sin();
        TYPING_DOT_BASE_OPACITY + TYPING_DOT_PEAK_BOOST * pulse
    } else {
        TYPING_DOT_BASE_OPACITY
    }
}

pub fn render_working_bubble(rush: RushTheme) -> AnyElement {
    render_typing_dots_bubble(rush)
}

pub fn render_active_run_bubble(run: &ConversationRun, rush: RushTheme) -> AnyElement {
    match run.state.as_str() {
        "awaiting_approval" => render_waiting_bubble("Waiting for input", rush),
        "awaiting_input" => render_waiting_bubble("Waiting for your response", rush),
        _ => render_typing_dots_bubble(rush),
    }
}

pub(crate) fn render_live_stream_bubble(
    run: &ConversationRun,
    live_text: Option<&SharedString>,
    live_thinking: Option<&SharedString>,
    md_style: TextViewStyle,
    rush: RushTheme,
) -> AnyElement {
    if matches!(
        run.state.as_str(),
        "awaiting_approval" | "awaiting_input"
    ) {
        return render_active_run_bubble(run, rush);
    }
    let has_text = live_text.is_some_and(|t| !t.is_empty());
    let has_thinking = live_thinking.is_some_and(|t| !t.is_empty());
    if !has_text && !has_thinking {
        return render_active_run_bubble(run, rush);
    }

    if let Some(markdown) = live_text.filter(|t| !t.is_empty()) {
        return v_flex()
            .w_full()
            .items_start()
            .pt_1()
            .child(render_assistant_markdown_bubble(
                SharedString::from(format!("live-md-{}", run.id)),
                SharedString::from(format!("live-copy-{}", run.id)),
                markdown.clone(),
                rush,
                md_style,
            ))
            .into_any_element();
    }

    let thinking = live_thinking.cloned().unwrap_or_default();
    v_flex()
        .w_full()
        .items_start()
        .pt_1()
        .child(
            v_flex()
                .max_w(relative(BUBBLE_MAX_SHARE))
                .gap_1()
                .px_4()
                .py_3()
                .rounded(RADIUS_LG)
                .bg(rush.item)
                .child(
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child("Thinking"),
                )
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(relative(1.45))
                        .text_color(rush.text_muted)
                        .child(thinking),
                ),
        )
        .into_any_element()
}

fn render_typing_dots_bubble(rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .items_start()
        .child(
            h_flex()
                .h(px(36.0))
                .items_center()
                .gap(px(5.0))
                .px(px(14.0))
                .rounded(RADIUS_LG)
                .bg(rush.item)
                .with_animation(
                    "chat-typing-dots",
                    Animation::new(Duration::from_millis(1500)).repeat(),
                    move |this, phase| {
                        this.children((0..3).map(|ix| {
                            div()
                                .size(px(7.0))
                                .rounded(RADIUS_PILL)
                                .bg(rush.text_muted.opacity(typing_dot_opacity(phase, ix)))
                        }))
                    },
                ),
        )
        .into_any_element()
}

fn render_waiting_bubble(label: &str, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .items_start()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .px_4()
                .py_2()
                .rounded(RADIUS_LG)
                .bg(rush.item)
                .child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.attention_fill))
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.attention)
                        .child(label.to_owned()),
                ),
        )
        .into_any_element()
}

pub fn render_failed_run_notice(error: Option<&str>, rush: RushTheme) -> AnyElement {
    // Inline borderless alert (DESIGN.md §4): status colour paired with an icon and label.
    h_flex()
        .max_w(relative(BUBBLE_MAX_SHARE))
        .items_start()
        .gap_2()
        .py_1()
        .child(
            div().h(px(18.0)).flex().items_center().child(
                Icon::new(IconName::CircleAlert)
                    .small()
                    .text_color(rush.danger),
            ),
        )
        .child(
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.danger)
                        .child("Run failed"),
                )
                .when_some(error.filter(|e| !e.trim().is_empty()), |this, err| {
                    this.child(
                        div()
                            .font(mono_font(gpui::FontWeight::NORMAL))
                            .text_size(TYPE_MICRO)
                            .line_height(px(16.0))
                            .text_color(rush.text_muted)
                            .child(err.to_owned()),
                    )
                }),
        )
        .into_any_element()
}

pub(crate) fn build_markdown_style(rush: &RushTheme) -> TextViewStyle {
    let mut code_block = StyleRefinement::default()
        .bg(rush.sunken)
        .rounded(RADIUS_MD)
        .font_family(MONO_FONT_FAMILY)
        .text_size(TYPE_MICRO);
    code_block.overflow.x = Some(gpui::Overflow::Scroll);

    let mut table = StyleRefinement::default();
    table.overflow.x = Some(gpui::Overflow::Scroll);

    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(0.6))
        .code_block(code_block)
        .table(table)
        .inline_code(HighlightStyle {
            background_color: Some(rush.fill),
            color: Some(rush.text),
            ..Default::default()
        });
    style.is_dark = rush.is_dark;
    style.highlight_theme = if rush.is_dark {
        HighlightTheme::default_dark()
    } else {
        HighlightTheme::default_light()
    };
    style
}
