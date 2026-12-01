use gpui::{
    AnyElement, Context, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled as _, div,
    prelude::FluentBuilder as _, px, relative, rems,
};
use gpui_component::{
    Icon, IconName, Sizable as _,
    clipboard::Clipboard,
    h_flex,
    highlighter::HighlightTheme,
    spinner::Spinner,
    text::{TextView, TextViewStyle},
    v_flex,
};

use crate::fonts::{MONO_FONT_FAMILY, mono_font};
use crate::models::{AgentSummary, ChatMessage, ConversationRun};
use crate::theme::{
    BUBBLE_MAX_WIDTH, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY, ghost_button, icon_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::helpers::{AgentTurn, renderable_message_markdown};
use crate::views::chat::view::ChatView;

const VISIBLE_NOTE_BOTS: usize = 3;

pub fn render_user_turn(message: &ChatMessage, add_top_gap: bool, rush: RushTheme) -> AnyElement {
    render_direct_operator_message(&message.content, None, add_top_gap, rush)
}

pub fn render_direct_operator_message(
    content: &str,
    status_footer: Option<String>,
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
                .max_w(BUBBLE_MAX_WIDTH)
                .px_4()
                .py_2()
                .rounded(RADIUS_LG)
                .bg(rush.user_bubble)
                .text_color(rush.on_user_bubble)
                .text_size(TYPE_BODY)
                .line_height(relative(1.5))
                .child(content.to_owned()),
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
    msg_key: &str,
    markdown: String,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    let block_key = msg_key.to_owned();
    div()
        .max_w(BUBBLE_MAX_WIDTH)
        .px_4()
        .py_3()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .text_color(rush.text)
        .text_size(TYPE_BODY)
        .line_height(relative(1.5))
        .child(
            TextView::markdown(SharedString::from(format!("md-{msg_key}")), markdown)
                .on_link_click(|href, _, _, cx| crate::views::links::open_message_link(href, cx))
                .selectable(true)
                .style(md_style)
                .code_block_actions(move |block, _, _| {
                    let code = block.code();
                    let lang = block.lang();
                    let copy_id = format!("copy-code-{block_key}-{}", code.len());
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

pub fn render_direct_bot_reply(item_id: &str, content: &str, rush: RushTheme) -> AnyElement {
    let md_style = build_markdown_style(&rush);
    v_flex()
        .w_full()
        .items_start()
        .pt_1()
        .child(render_assistant_markdown_bubble(
            item_id,
            content.to_owned(),
            rush,
            md_style,
        ))
        .into_any_element()
}

pub fn render_agent_turn(
    turn: &AgentTurn,
    live: bool,
    show_retry: bool,
    last_user_prompt: Option<String>,
    developer_mode: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let turn_id = turn.id.clone();
    // Developer mode: the turn's trace (its replies share one), opened on demand.
    let trace_id = developer_mode
        .then(|| turn.replies.iter().rev().find_map(|m| m.trace_id.clone()))
        .flatten();
    let combined_text = turn.combined_text();
    let allow_retry = !live && show_retry && last_user_prompt.is_some() && combined_text.is_empty();

    if combined_text.is_empty() && !allow_retry && trace_id.is_none() {
        return div().into_any_element();
    }

    let md_style = build_markdown_style(&rush);

    v_flex()
        .w_full()
        .items_start()
        .gap_1p5()
        .pt_1()
        .children(turn.replies.iter().enumerate().filter_map(|(ix, msg)| {
            let markdown = renderable_message_markdown(msg);
            // A reply with no text (tool calls only) draws no empty bubble.
            if markdown.trim().is_empty() {
                return None;
            }
            let msg_key = if msg.id.is_empty() {
                format!("{turn_id}-reply-{ix}")
            } else {
                msg.id.clone()
            };
            Some(render_assistant_markdown_bubble(&msg_key, markdown, rush, md_style.clone()))
        }))
        .when_some(trace_id, |this, trace_id| {
            this.child(trace_button(&format!("turn-{turn_id}"), trace_id, cx))
        })
        .when(allow_retry, |this| {
            let prompt = last_user_prompt.clone().unwrap();
            this.child(
                ghost_button(SharedString::from(format!("retry-turn-{turn_id}")))
                    .icon(IconName::RotateCw)
                    .label("Retry")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send_text(prompt.clone(), cx);
                    })),
            )
        })
        .into_any_element()
}

fn note_bot_identity<'a>(
    id: &'a str,
    agents: &'a [AgentSummary],
) -> (Option<&'a AgentSummary>, String, Option<&'a str>) {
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
    agents: &[AgentSummary],
    prefix: &str,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let shown = &target_agent_ids[..target_agent_ids.len().min(VISIBLE_NOTE_BOTS)];
    let hidden = target_agent_ids.len().saturating_sub(shown.len());
    let compact = target_agent_ids.len() >= VISIBLE_NOTE_BOTS;

    let mut row = h_flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap_1()
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(rush.text_subtle)
        .child(prefix.to_owned());

    if compact {
        let mut stack = h_flex().items_center();
        for (ix, id) in shown.iter().enumerate() {
            let (agent, _, _) = note_bot_identity(id, agents);
            let avatar_el = render_bot_avatar(agent, id, 18.0, cx);
            let target_id = id.clone();
            stack = stack.child(
                div()
                    .id(SharedString::from(format!(
                        "agent-note-{note_id}-compact-{ix}-{id}"
                    )))
                    .when(ix > 0, |this| this.ml(px(-4.0)))
                    .size(px(22.0))
                    .rounded(RADIUS_PILL)
                    .bg(rush.canvas)
                    .border_1()
                    .border_color(rush.canvas)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rush.fill))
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
                    .gap_1p5()
                    .rounded(RADIUS_PILL)
                    .pl(px(3.0))
                    .pr(px(6.0))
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
        .py_1()
        .justify_center()
        .child(row)
        .into_any_element()
}

/// Developer mode: opens the message's trace (web `MessageTraceButton`).
pub fn trace_button(key: &str, trace_id: String, cx: &mut Context<ChatView>) -> AnyElement {
    icon_button(SharedString::from(format!("trace-{key}")))
        .icon(IconName::Search)
        .xsmall()
        .tooltip("View message trace")
        .on_click(cx.listener(move |this, _, window, cx| {
            crate::views::chat::dev::open_trace(this.app_state().clone(), trace_id.clone(), window, cx);
        }))
        .into_any_element()
}

pub fn render_working_bubble(label: &str, rush: RushTheme) -> AnyElement {
    render_status_bubble(false, label.to_owned(), rush)
}

pub fn render_active_run_bubble(run: &ConversationRun, rush: RushTheme) -> AnyElement {
    let is_waiting = matches!(run.state.as_str(), "awaiting_approval" | "awaiting_input");
    let label = match run.state.as_str() {
        "awaiting_approval" => "Waiting for your approval…".to_owned(),
        "awaiting_input" => "Waiting for your response…".to_owned(),
        "queued" => "Queued…".to_owned(),
        _ => match run.active_tool.as_deref() {
            Some(tool) if !tool.is_empty() => format!("Running {tool}…"),
            _ => "Thinking…".to_owned(),
        },
    };
    render_status_bubble(is_waiting, label, rush)
}

fn render_status_bubble(is_waiting: bool, label: String, rush: RushTheme) -> AnyElement {
    let signal_color = if is_waiting {
        rush.attention_fill
    } else {
        rush.accent
    };
    let text_color = if is_waiting {
        rush.attention
    } else {
        rush.text_muted
    };

    h_flex()
        .items_center()
        .gap_2()
        .px_4()
        .py_2()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .child(if is_waiting {
            Icon::new(IconName::TriangleAlert)
                .xsmall()
                .text_color(signal_color)
                .into_any_element()
        } else {
            Spinner::new()
                .xsmall()
                .color(signal_color)
                .into_any_element()
        })
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(text_color)
                .child(label),
        )
        .into_any_element()
}

pub fn render_failed_run_notice(error: Option<&str>, rush: RushTheme) -> AnyElement {
    // Inline borderless alert (DESIGN.md §4): status colour paired with an icon and label.
    h_flex()
        .max_w(BUBBLE_MAX_WIDTH)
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

fn build_markdown_style(rush: &RushTheme) -> TextViewStyle {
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
