use gpui::{
    AnyElement, App, Context, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, div, prelude::FluentBuilder as _, px, relative, rems,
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
use crate::models::{AgentSummary, ConversationRun};
use crate::theme::{
    BUBBLE_MAX_SHARE, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY, ghost_button, icon_button,
};
use crate::views::chat::avatar::{
    STACK_OVERLAP_SHARE, render_bot_avatar, render_stacked_bot_avatar,
};
use crate::views::chat::presence::{BotPresence, render_presence_row};
use crate::views::chat::transcript::RenderedReply;
use crate::views::chat::view::ChatView;

const VISIBLE_NOTE_BOTS: usize = 3;

pub fn render_direct_operator_message(
    content: SharedString,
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
                .child(crate::views::links::operator_source_text(
                    &crate::models::spaces::tags_as_text(&content),
                )),
        )
        .into_any_element()
}

pub(super) fn render_assistant_markdown_bubble(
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
        .when_some(
            trace_id.zip(trace_element_id),
            |this, (trace_id, trace_el_id)| {
                this.child(trace_button_id(trace_el_id, trace_id.to_owned(), cx))
            },
        )
        .when(allow_retry, |this| {
            if let Some(prompt) = last_user_prompt.cloned() {
                this.child(
                    ghost_button(retry_element_id)
                        .icon(IconName::RotateCw)
                        .label(crate::theme::TRY_AGAIN)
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
) -> (
    Option<&'a crate::models::AgentSummary>,
    String,
    Option<&'a str>,
) {
    let agent = agents.iter().find(|a| a.matches_id(id));
    let name = crate::models::agent_display_name(id, agents).to_owned();
    let role = if id == "main" || agent.is_some_and(|a| a.is_main()) {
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
                    .when(ix > 0, |this| {
                        this.ml(px(-STACK_AVATAR * STACK_OVERLAP_SHARE))
                    })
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
            crate::views::chat::dev::open_trace(
                this.app_state().clone(),
                trace_id.clone(),
                window,
                cx,
            );
        }))
        .into_any_element()
}

pub fn trace_button(key: &str, trace_id: String, cx: &mut Context<ChatView>) -> AnyElement {
    trace_button_id(SharedString::from(format!("trace-{key}")), trace_id, cx)
}

/// A run still going (or waiting on the operator), told by the bot's avatar: its face and
/// motion show the state, the status line names the plan step it is on, a hover names the tool.
pub fn render_active_run_bubble(
    run: &ConversationRun,
    has_live_text: bool,
    agent: Option<&AgentSummary>,
    bot_id: &str,
    cx: &App,
) -> AnyElement {
    let presence = BotPresence::of_run(Some(run), has_live_text);
    render_presence_row(
        SharedString::from(format!("run-presence-{}", run.id)),
        agent,
        bot_id,
        presence,
        run.current_step(),
        super::presence::Work::new(run.active_tool.as_deref(), has_live_text),
        cx,
    )
}

/// A peer bot working on a message sent to it: only the step it is on is known, if it planned.
pub fn render_working_bubble(agent: Option<&AgentSummary>, bot_id: &str, cx: &App) -> AnyElement {
    render_presence_row(
        SharedString::from(format!("peer-presence-{bot_id}")),
        agent,
        bot_id,
        BotPresence::Working,
        agent.and_then(|a| a.current_step.as_deref()),
        Default::default(),
        cx,
    )
}

/// A live run in the transcript: one presence row that keeps its place and height for the
/// whole run, with the reply below it while the bot writes. The model's raw reasoning is not
/// shown; the status line carries the plan step instead.
pub(crate) fn render_live_stream_bubble(
    run: &ConversationRun,
    live_text: Option<&SharedString>,
    agent: Option<&AgentSummary>,
    bot_id: &str,
    md_style: TextViewStyle,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let waiting = matches!(run.state.as_str(), "awaiting_approval" | "awaiting_input");
    let live_text = live_text.filter(|t| !t.is_empty() && !waiting);
    let row = render_active_run_bubble(run, live_text.is_some(), agent, bot_id, cx);
    let Some(markdown) = live_text else {
        return row;
    };
    v_flex()
        .w_full()
        .items_start()
        .child(row)
        .child(
            div()
                .w_full()
                .pt_1()
                .child(render_assistant_markdown_bubble(
                    SharedString::from(format!("live-md-{}", run.id)),
                    SharedString::from(format!("live-copy-{}", run.id)),
                    markdown.clone(),
                    rush,
                    md_style,
                )),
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
            // Takes the rest of the row so a long reason wraps instead of running off the column.
            v_flex()
                .flex_1()
                .min_w_0()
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

    // An open table: rows ruled on the bubble fill, no frame of its own. A framed table needs
    // rounded corners, and gpui-base paints a scrolling table's corners over with the window
    // background, which shows as square white (or black) corners on the reply bubble's `item`
    // fill. Square corners paint no cover, and a wide table still scrolls sideways.
    let mut table = StyleRefinement::default()
        .bg(gpui::transparent_black())
        .border_0()
        .rounded(px(0.));
    table.overflow.x = Some(gpui::Overflow::Scroll);
    // The header row: heavier weight and a stronger rule under it than between body rows.
    let table_head = StyleRefinement::default()
        .bg(gpui::transparent_black())
        .text_color(rush.text)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .border_color(rush.border_strong);
    // No column rules: the open table separates rows only.
    let table_cell = StyleRefinement::default().border_color(gpui::transparent_black());

    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(0.6))
        .code_block(code_block)
        .table(table)
        .table_head(table_head)
        .table_cell(table_cell)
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
