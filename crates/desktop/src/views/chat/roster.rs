//! The "Bots" section of the app sidebar: a label with the New bot button, the search field
//! while Search is open, and one scrolling list of bots (Main first, then the team in order)
//! followed by matching conversations while searching.
//!
//! The roster reads and drives [`ChatView`] (search input, bot and conversation selection,
//! the New bot editor, attention states), so the shell renders it through
//! `chat_view.update(cx, |view, cx| roster::render(view, window, cx))`; the shell observes
//! the chat view so a change repaints the sidebar.

use chrono::DateTime;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    size,
};
use gpui_component::{
    Icon, IconName, VirtualListScrollHandle, h_flex, input::Input, scroll::ScrollableElement as _,
    tooltip::Tooltip, v_flex, v_virtual_list,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::client::LiveStreamDraft;
use crate::models::{AgentSummary, ChatMessage, ChatRole, ConversationSummary, TeamMessage};
use crate::shell::quota::{ExhaustedQuota, bot_exhausted_quota, exhausted_quotas};
use crate::state::NavSection;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, SmoothHoverExt as _, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, action_icon,
    field_control, section_label,
};
use crate::views::chat::helpers::{
    filter_conversations, is_human, is_visible_peer_chat_item, legacy_operator_board_wake_ids,
    renderable_message_markdown,
};
use crate::views::chat::parse_operator_message;
use crate::views::chat::presence::{
    BotPresence, Work, render_presence_avatar, static_presence_avatar,
};
use crate::views::chat::view::ChatView;

/// The presence avatar's size in a roster row.
const ROW_AVATAR_SIZE: f32 = 34.0;
/// A bot row: the avatar with 6px above and below.
const BOT_ROW_HEIGHT: f32 = ROW_AVATAR_SIZE + 12.0;
/// Skeleton rows the roster shows before the bot list arrives.
const ROSTER_SKELETON_ROWS: usize = 3;
/// The exhausted-provider clock on a bot's avatar: its own diameter, and the ring in the
/// sidebar's colour that separates it from the portrait. The presence badges (question,
/// alert) sit at the avatar's top-right, so the clock never meets them.
const CLOCK_BADGE_SIZE: f32 = 13.0;
const CLOCK_BADGE_RING: f32 = 2.0;
const CLOCK_GLYPH_SIZE: gpui::Pixels = px(9.0);

/// Sentence-case label for a conversation source key (`desktop` → `Desktop`).
fn conversation_source_label(source: &str) -> String {
    let words = source.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Separates a combined `"Name · Role"` bot label into `(display_name, role_tag)`.
/// Main always receives `"Main"` as its role tag; peers prefer an explicit `team_role`
/// and fall back to any suffix after `" · "`.
pub(crate) fn split_bot_name_and_role(
    raw_name: &str,
    team_role: Option<&str>,
    is_main: bool,
) -> (String, Option<String>) {
    let trimmed = raw_name.trim();
    let (base_name, name_role) = match trimmed.split_once(" · ") {
        Some((name, role)) if !name.trim().is_empty() && !role.trim().is_empty() => {
            (name.trim().to_owned(), Some(role.trim().to_owned()))
        }
        _ => (trimmed.to_owned(), None),
    };
    if is_main {
        return (base_name, Some("Main".to_owned()));
    }
    let role = team_role
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_owned)
        .or(name_role);
    (base_name, role)
}

fn strip_markdown_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find("](") {
            let label = &after_open[..close];
            let after_mid = &after_open[close + 2..];
            if let Some(end_paren) = after_mid.find(')') {
                out.push_str(label);
                rest = &after_mid[end_paren + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

/// Converts markdown or multi-line message text into a plain, single-line sidebar preview.
fn clean_message_preview(raw: &str) -> Option<String> {
    let mut words = Vec::new();
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("```") {
            continue;
        }
        let mut line = trimmed.trim_start_matches(['#', '>', ' ']);
        if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            line = rest;
        }
        let unlinked = strip_markdown_links(line)
            .replace("**", "")
            .replace("__", "")
            .replace('`', "");
        for token in unlinked.split_whitespace() {
            words.push(token.to_owned());
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

fn format_operator_preview(raw_content: &str) -> Option<String> {
    let plain = crate::models::spaces::tags_as_text(raw_content);
    let parsed = parse_operator_message(&plain);
    if let Some(text) = clean_message_preview(&parsed.text) {
        return Some(format!("You: {text}"));
    }
    if parsed.attachments.is_empty() {
        return None;
    }
    let has_images = parsed.attachments.iter().any(|a| a.is_image());
    Some(
        if has_images {
            "You: Sent an image"
        } else {
            "You: Sent an attachment"
        }
        .to_owned(),
    )
}

fn last_main_message_preview(
    messages: &[ChatMessage],
    live_draft: Option<&LiveStreamDraft>,
) -> Option<String> {
    if let Some(draft) = live_draft
        && let Some(preview) = clean_message_preview(&draft.text)
    {
        return Some(preview);
    }
    for msg in messages.iter().rev() {
        match msg.role {
            ChatRole::Tool | ChatRole::System => continue,
            ChatRole::User => {
                if crate::models::turn_senders(&msg.content).is_some() {
                    continue;
                }
                if let Some(preview) = format_operator_preview(&msg.content) {
                    return Some(preview);
                }
            }
            ChatRole::Assistant => {
                let md = renderable_message_markdown(msg);
                if let Some(preview) = clean_message_preview(&md) {
                    return Some(preview);
                }
                if let Some(widget) = msg
                    .rich_content
                    .as_ref()
                    .and_then(|rich| rich.ui_widgets().into_iter().next())
                    && let Some(preview) =
                        clean_message_preview(if widget.title.trim().is_empty() {
                            &widget.summary
                        } else {
                            &widget.title
                        })
                {
                    return Some(preview);
                }
            }
        }
    }
    None
}

fn last_peer_message_preview(
    bot_id: &str,
    agent: Option<&AgentSummary>,
    team_activity: &[TeamMessage],
    direct_messages: &[TeamMessage],
    cached_direct: Option<&TeamMessage>,
) -> Option<String> {
    let parse_ts = |raw: &str| {
        DateTime::parse_from_rfc3339(raw)
            .ok()
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(i64::MIN)
    };
    let legacy_board_ids = legacy_operator_board_wake_ids(
        team_activity
            .iter()
            .chain(direct_messages.iter())
            .chain(cached_direct),
    );
    let matches_bot = |id: &str| agent.map_or(id == bot_id, |a| a.matches_id(id));

    let mut candidates: Vec<(i64, usize, &str, &str, Option<&crate::models::RichContent>)> =
        Vec::new();
    if let Some(summary) = agent.and_then(|a| a.last_direct_message.as_ref())
        && (is_human(&summary.from_agent) || is_human(&summary.to_agent))
        && !summary.content.trim_start().starts_with("[Board task:")
    {
        candidates.push((
            parse_ts(&summary.created_at),
            0,
            summary.from_agent.as_str(),
            summary.content.as_str(),
            summary.rich_content.as_ref(),
        ));
    }

    for (ix, item) in team_activity
        .iter()
        .chain(direct_messages.iter())
        .chain(cached_direct)
        .filter(|item| {
            is_visible_peer_chat_item(item, &legacy_board_ids)
                && ((matches_bot(&item.to_agent) && is_human(&item.from_agent))
                    || (matches_bot(&item.from_agent) && is_human(&item.to_agent)))
        })
        .enumerate()
    {
        candidates.push((
            parse_ts(&item.created_at),
            ix + 1,
            item.from_agent.as_str(),
            item.content.as_str(),
            item.rich_content.as_ref(),
        ));
    }

    let (_, _, from_agent, content, rich_content) = candidates
        .into_iter()
        .max_by_key(|(ts, ix, ..)| (*ts, *ix))?;

    if is_human(from_agent) {
        return format_operator_preview(content);
    }

    let raw_text = rich_content
        .and_then(|rich| rich.markdown())
        .filter(|md| !md.trim().is_empty())
        .or_else(|| {
            rich_content
                .and_then(|rich| rich.ui_widgets().into_iter().next())
                .map(|w| {
                    if w.title.trim().is_empty() {
                        w.summary
                    } else {
                        w.title
                    }
                })
        })
        .unwrap_or_else(|| content.to_owned());
    clean_message_preview(&raw_text)
}

/// The clock badge at the avatar's bottom-right: a light danger disc with a danger clock,
/// hover for which provider is out and when it resets.
fn quota_clock_badge(
    bot_id: &str,
    exhausted: &ExhaustedQuota,
    rush: &crate::theme::RushTheme,
) -> AnyElement {
    let tip = SharedString::from(exhausted.tooltip(chrono::Local::now()));
    let total = CLOCK_BADGE_SIZE + 2.0 * CLOCK_BADGE_RING;
    div()
        .id(SharedString::from(format!("roster-quota-clock-{bot_id}")))
        .absolute()
        .right(px(-CLOCK_BADGE_RING))
        .bottom(px(-CLOCK_BADGE_RING))
        .size(px(total))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rush.chrome)
        .child(
            div()
                .size(px(CLOCK_BADGE_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(rush.danger_surface)
                .child(
                    Icon::new(KitIcon::Clock)
                        .size(CLOCK_GLYPH_SIZE)
                        .text_color(rush.danger),
                ),
        )
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .into_any_element()
}

// Bots and conversation hits share one scroll owner. The list creates
// elements only for the visible range.
enum RosterRow {
    Bot {
        id: String,
        presence: BotPresence,
    },
    /// A bot row before the server's bot list arrives.
    Skeleton(usize),
    Message(&'static str),
    Heading,
    Conversation(ConversationSummary),
}

impl RosterRow {
    fn height(&self) -> f32 {
        match self {
            Self::Bot { .. } | Self::Skeleton(_) => BOT_ROW_HEIGHT,
            Self::Message(_) => 46.,
            Self::Heading | Self::Conversation(_) => 38.,
        }
    }
}

/// The whole Bots section: it fills the height it is given, and only the list scrolls.
pub fn render(view: &ChatView, window: &mut Window, cx: &mut Context<ChatView>) -> AnyElement {
    let rush = *cx.rush_theme();
    let scroll = window.use_keyed_state("roster-scroll", cx, |_, _| VirtualListScrollHandle::new());
    let scroll = scroll.read(cx).clone();
    let app_state = view.app_state().read(cx);
    // A row is selected only while Home shows that bot's chat.
    let selected_bot_id = (app_state.active_section == NavSection::Chat).then(|| {
        app_state
            .active_bot_id
            .as_deref()
            .unwrap_or("main")
            .to_owned()
    });
    let active_conv_id = app_state.active_conversation_id.clone();
    // Until the server's bot list arrives, the roster holds skeleton rows: Main and the team
    // land in their places instead of Main alone with "No messages yet".
    let waiting_for_roster = app_state.awaiting_first_answer(app_state.agents_loaded);

    let search_query = view.search_input().read(cx).value().to_string();
    let query_lower = search_query.trim().to_ascii_lowercase();
    let matches_query = |a: &AgentSummary| {
        query_lower.is_empty()
            || a.name.to_ascii_lowercase().contains(&query_lower)
            || a.slug.to_ascii_lowercase().contains(&query_lower)
            || a.team_role
                .as_deref()
                .is_some_and(|r| r.to_ascii_lowercase().contains(&query_lower))
            || a.description.to_ascii_lowercase().contains(&query_lower)
    };

    let main_agent = app_state.agents.iter().find(|a| a.is_main());
    let mut peers: Vec<&AgentSummary> = app_state
        .agents
        .iter()
        .filter(|a| !a.is_main())
        .filter(|a| matches_query(a))
        .collect();
    // Keep teammates together without exposing reporting levels in chat.
    let ordered = if query_lower.is_empty() {
        crate::models::team_order(&app_state.agents, &peers)
            .into_iter()
            .map(|(agent, _)| agent)
            .collect()
    } else {
        peers.sort_by_cached_key(|a| (a.name.to_ascii_lowercase(), &a.id));
        peers
    };

    // Only waiting and blocked states affect a roster row.
    let mut rows = Vec::with_capacity(ordered.len() + 1);
    if waiting_for_roster {
        rows.extend((0..ROSTER_SKELETON_ROWS).map(RosterRow::Skeleton));
    }
    // Main is the first row (it shows when it matches a search).
    let main_listed = match main_agent {
        Some(agent) => matches_query(agent),
        None => query_lower.is_empty(),
    };
    if main_listed && !waiting_for_roster {
        rows.push(RosterRow::Bot {
            id: "main".to_owned(),
            presence: BotPresence::of_main(app_state, main_agent),
        });
    }
    for agent in ordered {
        rows.push(RosterRow::Bot {
            id: agent.id.clone(),
            presence: BotPresence::of_peer(agent, false),
        });
    }
    if rows.is_empty() {
        rows.push(RosterRow::Message("No matching bots"));
    }
    if view.search_open() && !query_lower.is_empty() {
        let matches = filter_conversations(&app_state.conversations, &search_query);
        if !matches.is_empty() {
            rows.push(RosterRow::Heading);
            rows.extend(matches.into_iter().cloned().map(RosterRow::Conversation));
        }
    }
    let sizes = rows
        .iter()
        .map(|row| size(px(0.), px(row.height())))
        .collect();
    let list = v_virtual_list(
        cx.entity(),
        "app-sidebar-bots-scroll",
        std::rc::Rc::new(sizes),
        move |view, range, _, cx| {
            let state = view.app_state().read(cx);
            let agents = &state.agents;
            let exhausted = exhausted_quotas(&state.subscriptions, chrono::Utc::now());
            let default_profile = state
                .capabilities
                .as_ref()
                .and_then(|c| c.effective_profile_id.as_deref());
            range
                .map(|ix| match &rows[ix] {
                    RosterRow::Skeleton(n) => crate::theme::skeleton_row(
                        "roster-skeleton",
                        *n,
                        Some(px(ROW_AVATAR_SIZE)),
                        TYPE_BODY,
                        Some(TYPE_MICRO),
                        &rush,
                        cx,
                    )
                    .h(px(BOT_ROW_HEIGHT))
                    .px(px(6.0))
                    .into_any_element(),
                    RosterRow::Message(label) => div()
                        .px_2()
                        .py_3()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_subtle)
                        .child(*label)
                        .into_any_element(),
                    RosterRow::Heading => section_label("Conversations", &rush)
                        .pt_3()
                        .pb_1()
                        .px_2()
                        .into_any_element(),
                    RosterRow::Bot { id, presence } => {
                        let is_main = id == "main";
                        let agent = agents.iter().find(|agent| agent.matches_id(id));
                        if agent.is_none() && !is_main {
                            return div().into_any_element();
                        }
                        let selected = selected_bot_id.as_deref() == Some(id.as_str());
                        let raw_name = agent.map_or_else(
                            || "Dino".to_owned(),
                            |agent| crate::models::agent_display_name(&agent.id, agents).to_owned(),
                        );
                        let (display_name, role_tag) = split_bot_name_and_role(
                            &raw_name,
                            agent.and_then(|a| a.team_role.as_deref()),
                            is_main,
                        );
                        let last_preview = if is_main {
                            last_main_message_preview(&state.messages, state.live_draft.as_ref())
                        } else {
                            last_peer_message_preview(
                                id,
                                agent,
                                &state.team_activity,
                                &state.direct_bot_messages,
                                state.peer_direct_previews.get(id),
                            )
                        };
                        let work = if is_main {
                            Work::main(state)
                        } else {
                            Work::default()
                        };
                        let step = if is_main {
                            state
                                .conversation_state
                                .as_ref()
                                .and_then(|s| s.active_run.as_ref())
                                .and_then(|r| r.current_step())
                        } else {
                            agent.and_then(|a| a.current_step.as_deref())
                        };
                        let status = if presence.needs_you() {
                            presence.status_line(None)
                        } else if presence.is_busy() {
                            presence.status_line_with_work(step, work, agent)
                        } else {
                            last_preview.unwrap_or_else(|| "No messages yet".to_owned())
                        };
                        let id = id.clone();
                        let row_group = SharedString::from(format!("bot-row-{id}"));
                        let avatar_el = if presence.is_busy() {
                            render_presence_avatar(
                                SharedString::from(format!("roster-face-{id}")),
                                agent,
                                &id,
                                ROW_AVATAR_SIZE,
                                *presence,
                                work,
                            )
                        } else {
                            static_presence_avatar(agent, &id, ROW_AVATAR_SIZE, *presence, cx)
                        };
                        let has_role_tag = role_tag.is_some();
                        let name_label = div()
                            .when(has_role_tag, |el| el.flex_shrink_0().max_w(px(136.0)))
                            .when(!has_role_tag, |el| el.min_w_0())
                            .truncate()
                            .type_size(TYPE_BODY)
                            .text_color(if selected || presence.needs_you() {
                                rush.text
                            } else {
                                rush.text_muted
                            })
                            .when(selected || presence.needs_you(), |label| {
                                label.font_weight(gpui::FontWeight::MEDIUM)
                            })
                            .child(display_name);
                        h_flex()
                            .id(row_group)
                            .w_full()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(6.0))
                            .h(px(BOT_ROW_HEIGHT))
                            .rounded(crate::theme::RADIUS_MD)
                            .cursor_pointer()
                            .bg(if selected {
                                rush.selection
                            } else {
                                gpui::transparent_black()
                            })
                            .smooth()
                            .transition_bg()
                            .when(!selected, |this| {
                                this.hover_bg(rush.fill).active_bg(rush.selection)
                            })
                            .on_click({
                                let id = id.clone();
                                cx.listener(move |this, _, _, cx| {
                                    this.show_bot(id.clone(), cx);
                                })
                            })
                            .child(
                                div()
                                    .relative()
                                    .size(px(ROW_AVATAR_SIZE))
                                    .flex_shrink_0()
                                    .child(avatar_el)
                                    .when_some(
                                        bot_exhausted_quota(agent, default_profile, &exhausted),
                                        |this, out| this.child(quota_clock_badge(&id, out, &rush)),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(name_label)
                                            .when_some(role_tag, |this, role| {
                                                let tone = if is_main {
                                                    crate::theme::TagTone::Accent
                                                } else {
                                                    crate::theme::TagTone::Neutral
                                                };
                                                this.child(crate::theme::truncating_tag(
                                                    role, tone, &rush,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .type_size(TYPE_MICRO)
                                            .text_color(if presence.needs_you() {
                                                rush.attention
                                            } else if presence.is_busy() {
                                                rush.accent_text
                                            } else {
                                                rush.text_subtle
                                            })
                                            .child(status),
                                    ),
                            )
                            .into_any_element()
                    }
                    RosterRow::Conversation(conv) => {
                        let conv_id = conv.id.clone();
                        let selected = conv_id == active_conv_id;
                        let title = conv.display_title();
                        h_flex()
                            .id(SharedString::from(format!("search-conv-{conv_id}")))
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_2()
                            .py_2()
                            .rounded(crate::theme::RADIUS_MD)
                            .cursor_pointer()
                            .bg(if selected {
                                rush.selection
                            } else {
                                gpui::transparent_black()
                            })
                            .smooth()
                            .transition_bg()
                            .when(!selected, |this| {
                                this.hover_bg(rush.fill).active_bg(rush.selection)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_conversation(conv_id.clone(), cx);
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(conversation_source_label(&conv.source)),
                            )
                            .into_any_element()
                    }
                })
                .collect()
        },
    )
    .track_scroll(&scroll)
    .size_full();

    v_flex()
        .w_full()
        .flex_1()
        .min_h_0()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .mt_1()
                .h(px(32.0))
                .pl(px(16.0))
                .pr_2()
                .items_center()
                .justify_between()
                .child(section_label("Bots", &rush))
                .child(
                    action_icon("roster-new-bot", KitIcon::Plus, "New bot").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.show_new_bot_editor(window, cx);
                        },
                    )),
                ),
        )
        .when(view.search_open(), |this| {
            this.child(
                div().px_3().pb_2().child(
                    field_control(Input::new(view.search_input()))
                        .cleanable(true)
                        .prefix(
                            Icon::new(IconName::Search)
                                .size(crate::theme::ICON_MD)
                                .text_color(rush.icon),
                        ),
                ),
            )
        })
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .px_2()
                .child(list)
                .vertical_scrollbar(&scroll),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AgentActivity, AgentMood};

    fn make_agent(id: &str, name: &str, is_main: bool, team_role: Option<&str>) -> AgentSummary {
        AgentSummary {
            id: id.to_owned(),
            slug: id.to_owned(),
            is_main,
            name: name.to_owned(),
            emoji: String::new(),
            workspace: String::new(),
            description: "Should not appear in roster".to_owned(),
            system_prompt: String::new(),
            rules: None,
            inbox_enabled: false,
            data_capable: false,
            claim_tags: None,
            temperament: None,
            color: None,
            avatar: None,
            team_role: team_role.map(str::to_owned),
            reports_to: None,
            autopull_paused: false,
            model_tier: None,
            profile_id: None,
            model: None,
            effort: None,
            resolved_model: None,
            model_source: None,
            mood: AgentMood::Idle,
            active_task: None,
            activity: Some(AgentActivity::Other),
            current_step: None,
            pending_inbox_count: 0,
            pending_approval_count: 0,
            last_completed_at: None,
            last_outcome_at: None,
            last_direct_message: None,
        }
    }

    fn make_chat_msg(id: &str, role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            id: id.to_owned(),
            role,
            content: content.to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: None,
            trace_id: None,
        }
    }

    fn make_team_msg(
        id: &str,
        from: &str,
        to: &str,
        content: &str,
        created_at: &str,
    ) -> TeamMessage {
        TeamMessage {
            id: id.to_owned(),
            from_agent: from.to_owned(),
            to_agent: to.to_owned(),
            content: content.to_owned(),
            read: true,
            created_at: created_at.to_owned(),
            state: "delivered".to_owned(),
            reply_to_message_id: None,
            failure_reason: None,
            kind: None,
            mission_id: None,
            loop_id: None,
            rich_content: None,
        }
    }

    #[test]
    fn split_bot_name_and_role_handles_main_explicit_and_combined_names() {
        assert_eq!(
            split_bot_name_and_role("Zulius", None, true),
            ("Zulius".to_owned(), Some("Main".to_owned()))
        );
        assert_eq!(
            split_bot_name_and_role("Architect · Engineering Lead", None, false),
            ("Architect".to_owned(), Some("Engineering Lead".to_owned()))
        );
        assert_eq!(
            split_bot_name_and_role("Kit · Ignored", Some("Frontend Engineer"), false),
            ("Kit".to_owned(), Some("Frontend Engineer".to_owned()))
        );
        assert_eq!(
            split_bot_name_and_role("SoloBot", None, false),
            ("SoloBot".to_owned(), None)
        );
    }

    #[test]
    fn clean_message_preview_strips_markdown_and_collapses_lines() {
        let md = "## Release Notes\n\n- Fixed **login** with `token`\n> Check [the docs](https://example.com) now\n```rust\nfn main() {}\n```";
        assert_eq!(
            clean_message_preview(md).as_deref(),
            Some("Release Notes Fixed login with token Check the docs now fn main() {}")
        );
        assert_eq!(clean_message_preview("   \n```txt\n```\n  "), None);
    }

    #[test]
    fn last_main_message_preview_skips_internal_messages_and_formats_operator_turn() {
        let empty: Vec<ChatMessage> = Vec::new();
        assert_eq!(last_main_message_preview(&empty, None), None);

        let msgs = vec![
            make_chat_msg("u1", ChatRole::User, "Hello Zulius"),
            make_chat_msg("a1", ChatRole::Assistant, "**All set!**"),
            make_chat_msg("t1", ChatRole::Tool, "tool output"),
        ];
        assert_eq!(
            last_main_message_preview(&msgs, None).as_deref(),
            Some("All set!")
        );

        let op_last = vec![
            make_chat_msg("a1", ChatRole::Assistant, "Earlier reply"),
            make_chat_msg(
                "u2",
                ChatRole::User,
                "Attached:\n- photo.png\nrushdino://source/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            ),
        ];
        assert_eq!(
            last_main_message_preview(&op_last, None).as_deref(),
            Some("You: Sent an image")
        );

        let op_text = vec![make_chat_msg("u3", ChatRole::User, "Review my PR please")];
        assert_eq!(
            last_main_message_preview(&op_text, None).as_deref(),
            Some("You: Review my PR please")
        );
    }

    #[test]
    fn last_peer_message_preview_strictly_filters_to_human_direct_messages() {
        let mut pip = make_agent("pip-uuid", "Pip", false, Some("Product Marketing"));
        pip.last_direct_message = Some(crate::models::AgentDirectMessagePreview {
            id: "srv-pip".to_owned(),
            from_agent: "pip-uuid".to_owned(),
            to_agent: "operator".to_owned(),
            content: "Hi, I'm Pip — Sales & Marketing.".to_owned(),
            rich_content: None,
            created_at: "2026-12-16T09:00:00Z".to_owned(),
        });
        let kit = make_agent("kit-uuid", "Kit · Frontend Engineer", false, None);
        let nora = make_agent("nora-uuid", "Nora", false, Some("Code & Security Review"));
        let minh = make_agent("minh-uuid", "Minh", false, Some("Product Manager"));

        let activity = vec![
            make_team_msg(
                "m1",
                "operator",
                "kit-uuid",
                "Can you check spacing?",
                "2026-12-16T10:00:00Z",
            ),
            make_team_msg(
                "m2",
                "minh-uuid",
                "kit-uuid",
                "Internal sync note",
                "2026-12-16T10:02:00Z",
            ),
            make_team_msg(
                "m-pip-bot",
                "vale-uuid",
                "pip-uuid",
                "Agreed. Your positioning matches.",
                "2026-12-16T10:30:00Z",
            ),
        ];
        let direct = vec![
            make_team_msg(
                "m3",
                "kit-uuid",
                "operator",
                "Updated sidebar spacing to 8px.",
                "2026-12-16T10:05:00Z",
            ),
            // Bot-to-bot and board wakes loaded in direct_messages while focused must stay hidden.
            make_team_msg(
                "m-nora-bot",
                "nora-uuid",
                "ethan-uuid",
                "Đã đọc AGENTS.md và review snaps...",
                "2026-12-16T10:15:00Z",
            ),
            make_team_msg(
                "m-nora-wake",
                "operator",
                "nora-uuid",
                "[Board task: Legacy audit]",
                "2026-12-16T10:20:00Z",
            ),
            TeamMessage {
                reply_to_message_id: Some("m-nora-wake".to_owned()),
                ..make_team_msg(
                    "m-nora-wake-reply",
                    "nora-uuid",
                    "operator",
                    "Audit done.",
                    "2026-12-16T10:21:00Z",
                )
            },
        ];

        assert_eq!(
            last_peer_message_preview("kit-uuid", Some(&kit), &activity, &direct, None).as_deref(),
            Some("Updated sidebar spacing to 8px.")
        );
        // Pip keeps its server-supplied direct preview even when team_activity has newer bot-to-bot chatter.
        assert_eq!(
            last_peer_message_preview("pip-uuid", Some(&pip), &activity, &[], None).as_deref(),
            Some("Hi, I'm Pip — Sales & Marketing.")
        );
        // Cached preview also preserves an older direct message when switching focus away.
        let cached_minh = make_team_msg(
            "m-minh-cached",
            "operator",
            "minh-uuid",
            "Draft the launch brief",
            "2026-12-16T08:00:00Z",
        );
        assert_eq!(
            last_peer_message_preview("minh-uuid", Some(&minh), &activity, &[], Some(&cached_minh))
                .as_deref(),
            Some("You: Draft the launch brief")
        );
        // Nora has only bot-to-bot + board wakes -> None ("No messages yet") whether focused or not.
        assert_eq!(
            last_peer_message_preview("nora-uuid", Some(&nora), &activity, &direct, None),
            None
        );
        assert_eq!(
            last_peer_message_preview("minh-uuid", Some(&minh), &activity, &[], None),
            None
        );
    }
}
