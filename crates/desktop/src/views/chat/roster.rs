//! The "Bots" section of the app sidebar: a label with the New bot button, the search field
//! while Search is open, and one scrolling list of bots (Main first, then the team in order)
//! followed by matching conversations while searching.
//!
//! The roster reads and drives [`ChatView`] (search input, bot and conversation selection,
//! the New bot editor, presence animation), so the shell renders it through
//! `chat_view.update(cx, |view, cx| roster::render(view, window, cx))`; the shell observes
//! the chat view so a change repaints the sidebar.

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

use crate::models::{AgentSummary, ConversationSummary};
use crate::shell::quota::{ExhaustedQuota, bot_exhausted_quota, exhausted_quotas};
use crate::state::NavSection;
use crate::theme::{
    ActiveRushTheme as _, RADIUS_XS, TYPE_BODY, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY,
    field_control, icon_button, section_label,
};
use crate::views::chat::helpers::filter_conversations;
use crate::views::chat::presence::{
    BotPresence, Work, render_presence_avatar, repaint_after, settle_presence,
};
use crate::views::chat::view::ChatView;

/// The presence avatar's size in a roster row.
const ROW_AVATAR_SIZE: f32 = 34.0;
/// A bot row: the avatar with 6px above and below.
const BOT_ROW_HEIGHT: f32 = ROW_AVATAR_SIZE + 12.0;
/// Corner radius of a bot row.
const BOT_ROW_RADIUS: f32 = 8.0;
/// The exhausted-provider clock on a bot's avatar: its own diameter, and the ring in the
/// sidebar's colour that separates it from the portrait. The presence badges (question,
/// alert) sit at the avatar's top-right, so the clock never meets them.
const CLOCK_BADGE_SIZE: f32 = 13.0;
const CLOCK_BADGE_RING: f32 = 2.0;
const CLOCK_GLYPH_SIZE: f32 = 9.0;
/// Extra left inset per team level.
const TEAM_INDENT: f32 = 18.0;

/// Sentence-case label for a conversation source key (`desktop` → `Desktop`).
fn conversation_source_label(source: &str) -> String {
    let words = source.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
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
                        .size(px(CLOCK_GLYPH_SIZE))
                        .text_color(rush.danger),
                ),
        )
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .into_any_element()
}

// Bots and conversation hits share one scroll owner. The list creates
// elements (and hence animation clocks) only for the visible range.
enum RosterRow {
    Bot {
        id: String,
        depth: usize,
        presence: BotPresence,
    },
    Message(&'static str),
    Heading,
    Conversation(ConversationSummary),
}

impl RosterRow {
    fn height(&self) -> f32 {
        match self {
            Self::Bot { .. } => BOT_ROW_HEIGHT,
            Self::Message(_) => 46.,
            Self::Heading | Self::Conversation(_) => 38.,
        }
    }
}

/// The whole Bots section: it fills the height it is given, and only the list scrolls.
pub fn render(view: &ChatView, window: &mut Window, cx: &mut Context<ChatView>) -> AnyElement {
    let hover = window.use_keyed_state("roster-hovered-bot", cx, |_, _| None::<SharedString>);
    let hovered = hover.read(cx).clone();
    let track_hover = move |bot_id: SharedString| {
        let hover = hover.clone();
        move |inside: &bool, _: &mut Window, cx: &mut gpui::App| {
            let current = hover.read(cx).as_ref();
            if *inside && current != Some(&bot_id) {
                hover.write(cx, Some(bot_id.clone()));
            } else if !*inside && current == Some(&bot_id) {
                hover.write(cx, None);
            }
        }
    };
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
    let waiting_for_roster = app_state.agents.is_empty() && !app_state.server_status.is_ready();

    let search_query = view.search_input().read(cx).value().to_string();
    let query_lower = search_query.trim().to_ascii_lowercase();
    let matches_query = |a: &AgentSummary| {
        query_lower.is_empty()
            || a.name.to_ascii_lowercase().contains(&query_lower)
            || a.slug.to_ascii_lowercase().contains(&query_lower)
            || a.description.to_ascii_lowercase().contains(&query_lower)
    };

    let main_agent = app_state.agents.iter().find(|a| a.is_main());
    let mut peers: Vec<&AgentSummary> = app_state
        .agents
        .iter()
        .filter(|a| !a.is_main())
        .filter(|a| matches_query(a))
        .collect();
    // With no search, bots show in team order: each manager followed by the bots that report
    // to it, indented one step per level. A search lists matches flat, by name.
    let ordered = if query_lower.is_empty() {
        crate::models::team_order(&app_state.agents, &peers)
    } else {
        peers.sort_by_cached_key(|a| (a.name.to_ascii_lowercase(), &a.id));
        peers.into_iter().map(|agent| (agent, 1)).collect()
    };

    // Presence per bot: Main from its live run, peers from messages they are working on.
    let main_raw = BotPresence::of_main(app_state, main_agent);
    let working_peers: std::collections::HashSet<String> = app_state
        .team_activity
        .iter()
        .chain(app_state.direct_bot_messages.iter())
        .filter(|m| matches!(m.state.as_str(), "pending" | "processing"))
        .map(|m| m.to_agent.clone())
        .collect();
    let mut wake: Option<std::time::Duration> = None;
    let mut settle = |bot_id: &str, raw: BotPresence| {
        let (shown, w) = settle_presence(&format!("roster:{bot_id}"), raw);
        wake = match (wake, w) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        shown
    };
    // Settle presence even for bots outside the viewport. Scrolling back to a finished bot
    // must not start a new six-second completion interval.
    let mut rows = Vec::with_capacity(ordered.len() + 1);
    // Main is the first row (it shows when it matches a search).
    let main_listed = match main_agent {
        Some(agent) => matches_query(agent),
        None => query_lower.is_empty(),
    };
    if main_listed {
        rows.push(RosterRow::Bot {
            id: "main".to_owned(),
            depth: 1,
            presence: settle("main", main_raw),
        });
    }
    for (agent, depth) in ordered {
        let raw = BotPresence::of_peer(agent, working_peers.contains(&agent.id));
        rows.push(RosterRow::Bot {
            id: agent.id.clone(),
            depth,
            presence: settle(&agent.id, raw),
        });
    }
    if rows.is_empty() {
        rows.push(RosterRow::Message(if waiting_for_roster {
            "Waiting for the bot list…"
        } else {
            "No matching bots"
        }));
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
    let list_hovered = hovered;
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
                    RosterRow::Message(label) => div()
                        .px_2()
                        .py_3()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_subtle)
                        .child(*label)
                        .into_any_element(),
                    RosterRow::Heading => section_label("Conversations", &rush)
                        .pt_3()
                        .pb_1()
                        .px_2()
                        .into_any_element(),
                    RosterRow::Bot {
                        id,
                        depth,
                        presence,
                    } => {
                        let is_main = id == "main";
                        let agent = agents.iter().find(|agent| agent.matches_id(id));
                        if agent.is_none() && !is_main {
                            return div().into_any_element();
                        }
                        let selected = selected_bot_id.as_deref() == Some(id.as_str());
                        let name = agent.map_or_else(
                            || "Dino".to_owned(),
                            |agent| crate::models::agent_display_name(&agent.id, agents).to_owned(),
                        );
                        let description = agent
                            .map(|agent| agent.description.trim())
                            .filter(|d| !d.is_empty());
                        let status = if presence.needs_you() {
                            presence.status_line(None)
                        } else if let Some(description) = description {
                            description.to_owned()
                        } else if is_main {
                            "Main bot".to_owned()
                        } else {
                            "Peer bot".to_owned()
                        };
                        let work = if is_main {
                            Work::main(state)
                        } else {
                            Work::default()
                        };

                        let id = id.clone();
                        let indent = depth.saturating_sub(1);
                        let row_group = SharedString::from(format!("bot-row-{id}"));
                        let avatar_id = SharedString::from(format!("roster-avatar-{id}"));
                        let name_label = div()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .line_height(px(20.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(name);
                        h_flex()
                            .id(row_group)
                            .on_hover(track_hover(id.clone().into()))
                            .w_full()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(6.0))
                            .h(px(BOT_ROW_HEIGHT))
                            .when(indent > 0, |this| {
                                this.pl(px(6.0 + TEAM_INDENT * indent as f32))
                            })
                            .rounded(px(BOT_ROW_RADIUS))
                            .cursor_pointer()
                            .bg(if selected {
                                rush.selection
                            } else {
                                gpui::transparent_black()
                            })
                            .when(!selected, |this| this.hover(move |s| s.bg(rush.fill)))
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
                                    .child(render_presence_avatar(
                                        avatar_id,
                                        agent,
                                        &id,
                                        ROW_AVATAR_SIZE,
                                        *presence,
                                        work,
                                        list_hovered.as_deref() == Some(id.as_str()),
                                    ))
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
                                            .min_w_0()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(if is_main {
                                                super::main_name::editable_name(
                                                    "roster-rename-main",
                                                    name_label,
                                                    view.app_state().clone(),
                                                )
                                                .into_any_element()
                                            } else {
                                                name_label.into_any_element()
                                            })
                                            .when(is_main, |this| {
                                                this.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(5.0))
                                                        .rounded(RADIUS_XS)
                                                        .bg(rush.item)
                                                        .text_size(TYPE_EYEBROW)
                                                        .line_height(px(16.0))
                                                        .text_color(rush.text_muted)
                                                        .child("Main"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_MICRO)
                                            .line_height(px(16.0))
                                            .text_color(if presence.needs_you() {
                                                rush.attention
                                            } else {
                                                rush.text_muted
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
                            .rounded(px(BOT_ROW_RADIUS))
                            .cursor_pointer()
                            .bg(if selected {
                                rush.selection
                            } else {
                                gpui::transparent_black()
                            })
                            .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_conversation(conv_id.clone(), cx);
                            }))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(TYPE_MICRO)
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

    let section = v_flex()
        .w_full()
        .flex_1()
        .min_h_0()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .h(px(32.0))
                .pl(px(16.0))
                .pr_2()
                .items_center()
                .justify_between()
                .child(section_label("Bots", &rush))
                .child(
                    icon_button("roster-new-bot")
                        .w(px(24.0))
                        .h(px(24.0))
                        .p_0()
                        .tooltip("New bot")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_new_bot_editor(window, cx);
                        }))
                        .child(Icon::new(IconName::Plus).size(px(14.0))),
                ),
        )
        .when(view.search_open(), |this| {
            this.child(
                div().px_3().pb_2().child(
                    field_control(Input::new(view.search_input()))
                        .cleanable(true)
                        .prefix(
                            Icon::new(IconName::Search)
                                .size(px(14.0))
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
        .into_any_element();
    repaint_after(wake, cx);
    section
}
