use std::collections::HashSet;

use gpui::{
    AnyElement, App, Context, HighlightStyle, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, StyledImage as _, div, img, prelude::FluentBuilder as _, px, rems,
};
use gpui_component::{
    Icon, IconName, h_flex, highlighter::HighlightTheme, text::TextViewStyle, tooltip::Tooltip,
    v_flex,
};

use crate::fonts::{MONO_FONT_FAMILY, mono_font};
use crate::models::{AgentSummary, ConversationRun, UiWidgetData};
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, SmoothHoverExt as _, TYPE_BODY,
    TYPE_MICRO, TYPE_SECONDARY, ghost_button,
};
use crate::views::chat::avatar::{
    STACK_OVERLAP_SHARE, render_bot_avatar, render_stacked_bot_avatar,
};
use crate::views::chat::message_row::{MESSAGE_AVATAR_SIZE, MESSAGE_GUTTER_GAP};
use crate::views::chat::presence::{BotPresence, render_presence_row};
use crate::views::chat::transcript::RenderedReply;
use crate::views::chat::view::ChatView;

const VISIBLE_NOTE_BOTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperatorAttachment {
    Source {
        name: String,
        id: String,
        href: String,
        is_image: bool,
    },
    LocalPath {
        path: String,
        name: String,
        is_image: bool,
    },
}

impl OperatorAttachment {
    pub(super) fn is_image(&self) -> bool {
        match self {
            Self::Source { is_image, .. } | Self::LocalPath { is_image, .. } => *is_image,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Source { name, .. } | Self::LocalPath { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedOperatorMessage {
    pub(crate) text: String,
    pub(crate) attachments: Vec<OperatorAttachment>,
}

fn valid_source_hex(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn display_name_for_path(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

/// Split an operator message into prose text and structured image/file attachments when an
/// `Attached:` trailer (or leading `Attached:` block with empty text) is present.
pub(crate) fn parse_operator_message(content: &str) -> ParsedOperatorMessage {
    let split = content.rsplit_once("\n\nAttached:\n").or_else(|| {
        let trimmed = content.trim_start_matches('\n');
        trimmed.strip_prefix("Attached:\n").map(|rest| ("", rest))
    });
    let Some((raw_text, block)) = split else {
        return ParsedOperatorMessage {
            text: content.to_owned(),
            attachments: Vec::new(),
        };
    };

    let mut attachments = Vec::new();
    let lines: Vec<&str> = block
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(id) = line
            .strip_prefix("rushdino://source/")
            .filter(|id| valid_source_hex(id))
        {
            attachments.push(OperatorAttachment::Source {
                name: "Attachment".to_owned(),
                id: id.to_owned(),
                href: line.to_owned(),
                is_image: false,
            });
            i += 1;
            continue;
        }
        if let Some(next) = lines.get(i + 1)
            && let Some(id) = next
                .strip_prefix("rushdino://source/")
                .filter(|id| valid_source_hex(id))
        {
            let name = line.strip_prefix("- ").unwrap_or(line).to_owned();
            let is_image = crate::views::composer::is_image_attachment_path(&name);
            attachments.push(OperatorAttachment::Source {
                name,
                id: id.to_owned(),
                href: (*next).to_owned(),
                is_image,
            });
            i += 2;
            continue;
        }
        let path = line.strip_prefix("- ").unwrap_or(line).trim();
        if !path.is_empty() {
            let name = display_name_for_path(path);
            let is_image = crate::views::composer::is_image_attachment_path(path);
            attachments.push(OperatorAttachment::LocalPath {
                path: path.to_owned(),
                name,
                is_image,
            });
        }
        i += 1;
    }

    if attachments.is_empty() {
        return ParsedOperatorMessage {
            text: content.to_owned(),
            attachments,
        };
    }

    ParsedOperatorMessage {
        text: raw_text.trim().to_owned(),
        attachments,
    }
}

fn render_operator_image(
    key: String,
    item: &OperatorAttachment,
    multi_tile: bool,
    rush: RushTheme,
) -> AnyElement {
    match item {
        OperatorAttachment::Source { name, id, href, .. } => {
            crate::views::links::SourceImagePreview {
                element_id: SharedString::from(key),
                source_id: id.clone(),
                href: href.clone(),
                name: name.clone(),
                rush,
                multi_tile,
            }
            .into_any_element()
        }
        OperatorAttachment::LocalPath { path, name, .. } => {
            let fallback_name = name.clone();
            let tip_name = name.clone();
            let placeholder = move || {
                v_flex()
                    .when(multi_tile, |el| el.size(px(120.0)).p_2())
                    .when(!multi_tile, |el| el.w(px(200.0)).h(px(120.0)).p_3())
                    .gap_1p5()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(gpui_kit_assets::IconName::Image)
                            .size(crate::theme::ICON_LG)
                            .text_color(rush.icon),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(fallback_name.clone()),
                    )
                    .into_any_element()
            };
            let path_buf = std::path::PathBuf::from(path);
            let radius = if multi_tile { RADIUS_MD } else { RADIUS_LG };
            let media = if multi_tile {
                img(path_buf)
                    .size(px(120.0))
                    .rounded(radius)
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(placeholder)
            } else {
                img(path_buf)
                    .max_w(px(280.0))
                    .max_h(px(220.0))
                    .rounded(radius)
                    .object_fit(ObjectFit::Contain)
                    .with_fallback(placeholder)
            };
            div()
                .id(SharedString::from(key))
                .rounded(if multi_tile { RADIUS_MD } else { RADIUS_LG })
                .bg(rush.sunken)
                .border_1()
                .border_color(rush.hair)
                .overflow_hidden()
                .tooltip(move |window, cx| Tooltip::new(tip_name.clone()).build(window, cx))
                .child(media)
                .into_any_element()
        }
    }
}

fn render_operator_file_chip(
    key: String,
    item: &OperatorAttachment,
    rush: RushTheme,
) -> AnyElement {
    let category = crate::views::composer::attachment_category(item.name(), false);
    let (badge_fg, badge_bg) = category.colors(rush);
    let display_name = item.name().to_owned();
    let tooltip_name = display_name.clone();
    let subtitle = category.kind_description(item.name());
    let chip = h_flex()
        .id(SharedString::from(key))
        .h(px(56.0))
        .min_w(px(196.0))
        .max_w(px(280.0))
        .px_2p5()
        .gap_2p5()
        .items_center()
        .rounded(RADIUS_MD)
        .bg(rush.item)
        .border_1()
        .border_color(rush.hair)
        .tooltip(move |window, cx| Tooltip::new(tooltip_name.clone()).build(window, cx))
        .child(
            div()
                .size(px(36.0))
                .flex_shrink_0()
                .rounded(RADIUS_SM)
                .bg(badge_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(category.icon())
                        .size(crate::theme::ICON_LG)
                        .text_color(badge_fg),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text)
                        .child(display_name),
                )
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(subtitle),
                ),
        );
    match item {
        OperatorAttachment::Source { href, .. } => {
            let href = href.clone();
            chip.cursor_pointer()
                .smooth()
                .hover_bg(rush.fill)
                .on_click(move |_, _, cx| crate::views::links::open_message_link(&href, cx))
                .into_any_element()
        }
        OperatorAttachment::LocalPath { .. } => chip.into_any_element(),
    }
}

pub fn render_direct_operator_message(
    content: SharedString,
    add_top_gap: bool,
    rush: RushTheme,
) -> AnyElement {
    let plain = crate::models::spaces::tags_as_text(&content);
    let parsed = parse_operator_message(&plain);
    let mut column = v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_1p5()
        .when(add_top_gap, |this| this.pt_1p5());

    if parsed.attachments.is_empty() {
        return column
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_color(rush.text)
                    .prose_size(TYPE_BODY)
                    .child(crate::views::links::operator_source_text(&plain)),
            )
            .into_any_element();
    }

    let images: Vec<(usize, &OperatorAttachment)> = parsed
        .attachments
        .iter()
        .enumerate()
        .filter(|(_, a)| a.is_image())
        .collect();
    let files: Vec<(usize, &OperatorAttachment)> = parsed
        .attachments
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.is_image())
        .collect();

    if !images.is_empty() {
        let multi = images.len() > 1;
        column = column.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_start()
                .gap_1p5()
                .children(images.into_iter().map(|(ix, item)| {
                    render_operator_image(format!("op-img-{ix}"), item, multi, rush)
                })),
        );
    }

    if !files.is_empty() {
        column = column.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .justify_start()
                .gap_1p5()
                .children(files.into_iter().map(|(ix, item)| {
                    render_operator_file_chip(format!("op-file-{ix}"), item, rush)
                })),
        );
    }

    if !parsed.text.is_empty() {
        column = column.child(
            div()
                .w_full()
                .min_w_0()
                .text_color(rush.text)
                .prose_size(TYPE_BODY)
                .child(parsed.text),
        );
    }

    column.into_any_element()
}

pub(super) fn render_assistant_markdown_bubble(
    element_id: SharedString,
    copy_prefix: SharedString,
    markdown: SharedString,
    rush: RushTheme,
    md_style: TextViewStyle,
) -> AnyElement {
    crate::views::chat::bubbles::render_segmented_message_bubbles(
        element_id,
        copy_prefix,
        markdown,
        rush,
        md_style,
    )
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
        .min_w_0()
        .items_start()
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
pub(crate) fn render_peer_bot_reply(
    element_id: SharedString,
    copy_prefix: SharedString,
    content: SharedString,
    ui_widgets: &[UiWidgetData],
    widget_code_views: &HashSet<String>,
    rush: RushTheme,
    md_style: TextViewStyle,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let has_text = !content.trim().is_empty();
    let widgets: Vec<AnyElement> = ui_widgets
        .iter()
        .enumerate()
        .map(|(ix, widget)| {
            super::bubbles::render_ui_widget_bubble(
                SharedString::from(format!("{element_id}-ui-{ix}")),
                widget,
                widget_code_views.contains(&widget.id),
                rush,
                md_style.clone(),
                cx,
            )
        })
        .collect();
    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_1p5()
        .when(has_text, |this| {
            this.child(render_assistant_markdown_bubble(
                element_id,
                copy_prefix,
                content,
                rush,
                md_style,
            ))
        })
        .children(widgets)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_agent_turn(
    replies: &[RenderedReply],
    widget_code_views: &HashSet<String>,
    allow_retry: bool,
    retry_element_id: SharedString,
    last_user_prompt: Option<&SharedString>,
    md_style: TextViewStyle,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    if replies.is_empty() && !allow_retry {
        return div().into_any_element();
    }

    let mut reply_elements: Vec<AnyElement> = Vec::new();
    for reply in replies {
        if !reply.markdown.trim().is_empty() {
            reply_elements.push(render_assistant_markdown_bubble(
                reply.element_id.clone(),
                reply.copy_prefix.clone(),
                reply.markdown.clone(),
                rush,
                md_style.clone(),
            ));
        }
        for (ix, widget) in reply.ui_widgets.iter().enumerate() {
            reply_elements.push(super::bubbles::render_ui_widget_bubble(
                SharedString::from(format!("{}-ui-{ix}", reply.element_id)),
                widget,
                widget_code_views.contains(&widget.id),
                rush,
                md_style.clone(),
                cx,
            ));
        }
    }

    v_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_1p5()
        .children(reply_elements)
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
        .type_size(TYPE_MICRO)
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
                    .pl(px(3.0))
                    .pr_2()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .cursor_pointer()
                    .smooth()
                    .hover_bg(rush.fill)
                    .hover_text(rush.text)
                    .active_bg(rush.selection)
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
    crate::theme::icon_button_xs(element_id)
        .icon(IconName::Search)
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

/// The status line names the current plan step, and hovering reveals the tool.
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
                .pl(px(MESSAGE_AVATAR_SIZE + MESSAGE_GUTTER_GAP))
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
        .w_full()
        .min_w_0()
        .items_start()
        .gap_2()
        .py_1()
        .child(
            div().h(px(18.0)).flex().items_center().child(
                Icon::new(IconName::CircleAlert)
                    .size(crate::theme::ICON_MD)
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
                        .type_size(TYPE_SECONDARY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.danger)
                        .child("Run failed"),
                )
                .when_some(error.filter(|e| !e.trim().is_empty()), |this, err| {
                    this.child(
                        div()
                            .font(mono_font(gpui::FontWeight::NORMAL))
                            .type_size(TYPE_MICRO)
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
        .type_size(TYPE_MICRO);
    code_block.overflow.x = Some(gpui::Overflow::Scroll);
    code_block.restrict_scroll_to_axis = Some(true);

    // An open table: rows ruled on the bubble fill, no frame of its own. A framed table needs
    // rounded corners, and gpui-base paints a scrolling table's corners over with the window
    // background, which shows as square white (or black) corners on the reply bubble's `item`
    // fill. Square corners paint no cover, and a wide table still scrolls sideways.
    let mut table = StyleRefinement::default()
        .bg(gpui::transparent_black())
        .border_0()
        .rounded_none()
        .tabular_nums();
    table.overflow.x = Some(gpui::Overflow::Scroll);
    table.restrict_scroll_to_axis = Some(true);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_operator_message_separates_source_and_local_images_from_text() {
        let hex = "a".repeat(64);
        let msg = format!(
            "Check this\n\nAttached:\nshot.png\nrushdino://source/{hex}\nspec.pdf\nrushdino://source/{hex}"
        );
        let parsed = parse_operator_message(&msg);
        assert_eq!(parsed.text, "Check this");
        assert_eq!(parsed.attachments.len(), 2);
        assert!(parsed.attachments[0].is_image());
        assert_eq!(parsed.attachments[0].name(), "shot.png");
        assert!(!parsed.attachments[1].is_image());
        assert_eq!(parsed.attachments[1].name(), "spec.pdf");

        let img_only = format!("\n\nAttached:\ncover.webp\nrushdino://source/{hex}");
        let parsed_only = parse_operator_message(&img_only);
        assert_eq!(parsed_only.text, "");
        assert_eq!(parsed_only.attachments.len(), 1);
        assert!(parsed_only.attachments[0].is_image());

        let local = parse_operator_message("Look\n\nAttached:\n- /tmp/mock.png");
        assert_eq!(local.text, "Look");
        assert_eq!(
            local.attachments,
            vec![OperatorAttachment::LocalPath {
                path: "/tmp/mock.png".into(),
                name: "mock.png".into(),
                is_image: true,
            }]
        );

        let plain = parse_operator_message("Just plain text");
        assert_eq!(plain.text, "Just plain text");
        assert!(plain.attachments.is_empty());
    }

    #[test]
    fn parse_operator_message_preserves_rich_document_types() {
        let hex = "b".repeat(64);
        let msg = format!(
            "Attached docs\n\nAttached:\nreport.pdf\nrushdino://source/{hex}\nnotes.txt\nrushdino://source/{hex}\nbudget.csv\nrushdino://source/{hex}"
        );
        let parsed = parse_operator_message(&msg);
        assert_eq!(parsed.text, "Attached docs");
        assert_eq!(parsed.attachments.len(), 3);
        assert!(parsed.attachments.iter().all(|a| !a.is_image()));
        assert_eq!(
            crate::views::composer::attachment_category(parsed.attachments[0].name(), false)
                .kind_description(parsed.attachments[0].name()),
            "PDF Document"
        );
        assert_eq!(
            crate::views::composer::attachment_category(parsed.attachments[1].name(), false)
                .kind_description(parsed.attachments[1].name()),
            "Text Document"
        );
        assert_eq!(
            crate::views::composer::attachment_category(parsed.attachments[2].name(), false)
                .kind_description(parsed.attachments[2].name()),
            "Spreadsheet"
        );
    }
}
