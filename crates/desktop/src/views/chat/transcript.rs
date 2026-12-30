use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use chrono::Local;
use gpui::{
    AnyElement, App, Context, FollowMode, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, list,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, h_flex, scroll::ScrollableElement as _, text::TextViewStyle, v_flex,
};

use crate::client::LiveStreamDraft;
use crate::models::{
    AgentMood, AgentSummary, ChatMessage, ChatRole, ConversationRun, InputRequest, TeamMessage,
    UiWidgetData, turn_senders,
};
use crate::shell::WINDOW_HEADER_HEIGHT;
use crate::shell::window_drag;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, CONTROL_HEIGHT, POPOVER_TRAVEL, RADIUS_PILL, RushTheme,
    SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY, ghost_button, portrait_aura, reveal_share,
};
use crate::views::chat::avatar::bot_accent;
use crate::views::chat::bubbles::{
    MessageBubble, message_menu, part_actions, segment_message_bubbles, widget_actions,
};
use crate::views::chat::helpers::{
    BotOption, TranscriptTurn, active_bot_option, build_bot_options, format_day_label_with_today,
    group_agent_notes_by_turn_index, group_messages_into_turns, is_human, is_main_actor,
    paginate_turns, parse_timestamp_ms, visible_peer_chat_messages,
};
use crate::views::chat::input_requests::render_pending_input_request;
use crate::views::chat::message_row::{
    MESSAGE_AVATAR_SIZE, MESSAGE_GROUP_GAP, MESSAGE_GUTTER_GAP, MessageAuthor, SlackMessageRow,
    ThreadSide, bot_message_avatar, copy_action_button, message_clock_time, operator_avatar,
    should_group_consecutive,
};
use crate::views::chat::motion::{EnterMotion, ReplyPacer, animate_enter};
use crate::views::chat::presence::{BotPresence, static_presence_avatar};
use crate::views::chat::team_line::{
    TeamActivity, TeamExchange, one_line, render_team_exchanges, render_team_note,
    render_team_summary,
};
use crate::views::chat::turn_cards::{
    parse_operator_message, render_agent_turn, render_direct_operator_message,
    render_failed_run_notice, render_peer_bot_reply, trace_button_id,
};
use crate::views::chat::view::ChatView;

/// Column gap between compact grouped transcript rows.
const SAME_SENDER_GAP: Pixels = px(2.0);
/// Extra top space on a non-compact row (sender change or >5m gap), reaching `8px` total.
const SENDER_CHANGE_EXTRA: Pixels = px(6.0);
/// Extra top space before a team line on a row of its own, so it sits `12px` from the bubble
/// above.
const NOTE_EXTRA: Pixels = px(8.0);
/// Extra top space on the row after a note, so the bubble it introduces sits `8px` below it.
const AFTER_NOTE_EXTRA: Pixels = px(4.0);

#[derive(Clone)]
pub(crate) struct RenderedReply {
    pub element_id: SharedString,
    pub copy_prefix: SharedString,
    pub markdown: SharedString,
    pub bubbles: Arc<Vec<MessageBubble>>,
    pub ui_widgets: Vec<UiWidgetData>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TranscriptCacheKey {
    pub conversation_id: String,
    pub active_bot_id: Option<String>,
    pub developer_mode: bool,
    pub visible_turn_limit: usize,
    pub messages_version: u64,
    pub agents_version: u64,
    pub activity_version: u64,
    pub direct_messages_version: u64,
    pub conv_state_version: u64,
    pub live_draft_version: u64,
    pub connection_generation: u64,
    pub has_older_messages: bool,
    pub messages_ptr: usize,
    pub messages_len: usize,
    pub agents_len: usize,
    pub activity_len: usize,
    pub direct_len: usize,
}

pub(crate) enum TranscriptRow {
    LoadOlder {
        hidden_turns: usize,
    },
    DayDivider(SharedString),
    MainUserTurn {
        content: SharedString,
        content_len: usize,
        id: String,
        created_at: Option<String>,
        compact: bool,
        trace_id: Option<String>,
        trace_element_id: Option<SharedString>,
        extra_top: Pixels,
    },
    MainAgentTurn {
        turn_id: String,
        replies: Vec<RenderedReply>,
        combined_text_len: usize,
        created_at: Option<String>,
        compact: bool,
        live: bool,
        show_retry: bool,
        allow_retry: bool,
        retry_element_id: SharedString,
        last_user_prompt: Option<SharedString>,
        trace_id: Option<String>,
        trace_element_id: Option<SharedString>,
        /// The bots' messages that led to this reply, summed up in its header.
        team: Option<TeamActivity>,
        extra_top: Pixels,
    },
    /// Messages bots sent each other that no reply of the chat's bot followed (yet): one line
    /// for the whole stretch. While planning, one per dispatch group or bot-started turn.
    TeamNote {
        activity: TeamActivity,
        extra_top: Pixels,
    },
    PeerOperatorMessage {
        id: String,
        content: SharedString,
        content_len: usize,
        created_at: Option<String>,
        compact: bool,
        extra_top: Pixels,
    },
    PeerBotReply {
        id: String,
        element_id: SharedString,
        copy_prefix: SharedString,
        content: SharedString,
        bubbles: Arc<Vec<MessageBubble>>,
        content_len: usize,
        created_at: Option<String>,
        compact: bool,
        ui_widgets: Vec<UiWidgetData>,
        /// The bots' messages that led to this reply, summed up in its header.
        team: Option<TeamActivity>,
        extra_top: Pixels,
    },
    FailedRun {
        error: Option<String>,
        extra_top: Pixels,
    },
    PendingInputRequest {
        request: Box<InputRequest>,
        primary: bool,
        extra_top: Pixels,
    },
}

impl TranscriptRow {
    pub(crate) fn extra_top(&self) -> Pixels {
        match self {
            Self::LoadOlder { .. } | Self::DayDivider(_) => px(0.0),
            Self::MainUserTurn { extra_top, .. }
            | Self::MainAgentTurn { extra_top, .. }
            | Self::TeamNote { extra_top, .. }
            | Self::PeerOperatorMessage { extra_top, .. }
            | Self::PeerBotReply { extra_top, .. }
            | Self::FailedRun { extra_top, .. }
            | Self::PendingInputRequest { extra_top, .. } => *extra_top,
        }
    }

    fn extra_top_mut(&mut self) -> Option<&mut Pixels> {
        match self {
            Self::LoadOlder { .. } | Self::DayDivider(_) => None,
            Self::MainUserTurn { extra_top, .. }
            | Self::MainAgentTurn { extra_top, .. }
            | Self::TeamNote { extra_top, .. }
            | Self::PeerOperatorMessage { extra_top, .. }
            | Self::PeerBotReply { extra_top, .. }
            | Self::FailedRun { extra_top, .. }
            | Self::PendingInputRequest { extra_top, .. } => Some(extra_top),
        }
    }

    fn is_note(&self) -> bool {
        matches!(self, Self::TeamNote { .. })
    }

    /// The chat bot's reply a stretch of team messages can lead to: its team slot, compact
    /// flag and top space.
    fn reply_team_slot(&mut self) -> Option<(&mut Option<TeamActivity>, &mut bool, &mut Pixels)> {
        match self {
            Self::MainAgentTurn {
                team,
                compact,
                extra_top,
                ..
            }
            | Self::PeerBotReply {
                team,
                compact,
                extra_top,
                ..
            } => Some((team, compact, extra_top)),
            _ => None,
        }
    }

    pub(crate) fn is_message(&self) -> bool {
        matches!(
            self,
            Self::MainUserTurn { .. }
                | Self::MainAgentTurn { .. }
                | Self::PeerOperatorMessage { .. }
                | Self::PeerBotReply { .. }
        )
    }

    pub(crate) fn is_compact_message(&self) -> bool {
        match self {
            Self::MainUserTurn { compact, .. }
            | Self::MainAgentTurn { compact, .. }
            | Self::PeerOperatorMessage { compact, .. }
            | Self::PeerBotReply { compact, .. } => *compact,
            _ => false,
        }
    }
}

/// Whether a message opens a new group after another message, so it takes [`MESSAGE_GROUP_GAP`]
/// above it: another sender, or the same one minutes later.
pub(crate) fn starts_message_group(prev: Option<&TranscriptRow>, curr: &TranscriptRow) -> bool {
    prev.is_some_and(TranscriptRow::is_message) && curr.is_message() && !curr.is_compact_message()
}

pub(crate) struct TranscriptPlan {
    pub rows: Vec<TranscriptRow>,
    pub keys: Vec<String>,
    pub tail_fp: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ListSyncPlan {
    Unchanged,
    Reset(usize),
    Splice {
        start: usize,
        replace: usize,
        with: usize,
    },
    PrependAndTail {
        old_prefix: usize,
        new_prefix: usize,
        tail_range: Option<(usize, usize, usize)>,
        remeasure: Option<Range<usize>>,
    },
    Remeasure(Range<usize>),
}

fn is_header_key(key: &str) -> bool {
    key.starts_with("load-older") || key.starts_with("day:")
}

pub(crate) fn plan_list_sync(
    old_keys: &[String],
    old_fp: u64,
    new_keys: &[String],
    new_fp: u64,
) -> ListSyncPlan {
    if old_keys.is_empty() || new_keys.is_empty() {
        if old_keys.is_empty() && new_keys.is_empty() {
            return ListSyncPlan::Unchanged;
        }
        return ListSyncPlan::Reset(new_keys.len());
    }
    if old_keys == new_keys {
        if old_fp == new_fp {
            return ListSyncPlan::Unchanged;
        }
        let start = new_keys.len().saturating_sub(2);
        return ListSyncPlan::Remeasure(start..new_keys.len());
    }

    // Detect prepended older history (`load-older` / earlier turns) so the current viewport anchor stays put.
    if let Some((old_anchor, anchor_key)) =
        old_keys.iter().enumerate().find(|(_, k)| !is_header_key(k))
        && let Some(new_anchor) = new_keys.iter().position(|k| k == anchor_key)
        && (old_anchor != new_anchor || old_keys[..old_anchor] != new_keys[..new_anchor])
    {
        let old_suffix = &old_keys[old_anchor..];
        let new_suffix = &new_keys[new_anchor..];
        let common_suffix = old_suffix
            .iter()
            .zip(new_suffix.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let tail_range = if common_suffix < old_suffix.len() || common_suffix < new_suffix.len() {
            Some((
                new_anchor + common_suffix,
                old_suffix.len() - common_suffix,
                new_suffix.len() - common_suffix,
            ))
        } else {
            None
        };
        let remeasure = (tail_range.is_none() && old_fp != new_fp).then(|| {
            let start = new_keys.len().saturating_sub(2);
            start..new_keys.len()
        });
        return ListSyncPlan::PrependAndTail {
            old_prefix: old_anchor,
            new_prefix: new_anchor,
            tail_range,
            remeasure,
        };
    }

    let common = old_keys
        .iter()
        .zip(new_keys.iter())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return ListSyncPlan::Reset(new_keys.len());
    }
    ListSyncPlan::Splice {
        start: common,
        replace: old_keys.len() - common,
        with: new_keys.len() - common,
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_transcript_plan(
    active_bot: &BotOption,
    combined_messages: &[ChatMessage],
    direct_messages: &[TeamMessage],
    team_activity: &[TeamMessage],
    agents: &[AgentSummary],
    active_run: Option<&ConversationRun>,
    pending_requests: &[InputRequest],
    visible_turn_limit: usize,
    bot_is_working: bool,
    developer_mode: bool,
) -> TranscriptPlan {
    build_transcript_plan_with_older(
        active_bot,
        combined_messages,
        direct_messages,
        team_activity,
        agents,
        active_run,
        None,
        pending_requests,
        visible_turn_limit,
        bot_is_working,
        developer_mode,
        false,
        &mut ReplyPacer::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_transcript_plan_with_older(
    active_bot: &BotOption,
    combined_messages: &[ChatMessage],
    direct_messages: &[TeamMessage],
    team_activity: &[TeamMessage],
    agents: &[AgentSummary],
    active_run: Option<&ConversationRun>,
    live_draft: Option<&LiveStreamDraft>,
    pending_requests: &[InputRequest],
    visible_turn_limit: usize,
    bot_is_working: bool,
    developer_mode: bool,
    has_older_server: bool,
    pacer: &mut ReplyPacer,
) -> TranscriptPlan {
    let mut rows = Vec::new();
    let mut keys = Vec::new();
    let is_live = active_bot.is_main && active_run.is_some_and(ConversationRun::is_active);
    let _has_pending_requests = !pending_requests.is_empty();
    let today = Local::now().date_naive();
    let main_id = agents.iter().find(|a| a.is_main()).map(|a| a.id.as_str());
    let main_bot = main_id.unwrap_or("main");
    let mut shown_wakes: HashSet<String> = HashSet::new();

    if active_bot.is_main {
        let mut turns = group_messages_into_turns(combined_messages);
        let now = std::time::Instant::now();
        if let Some(TranscriptTurn::Agent(turn)) = turns.last_mut() {
            let ids: Vec<_> = turn.replies.iter().map(|msg| msg.id.as_str()).collect();
            let shown = pacer.visible(&ids, now, |i| turn.reply_markdowns[i].to_string());
            if shown < turn.replies.len() {
                turn.replies.truncate(shown);
                turn.reply_markdowns.truncate(shown);
                turn.combined_text_len =
                    turn.reply_markdowns.iter().map(|s| s.len()).sum::<usize>()
                        + shown.saturating_sub(1) * 2;
            }
        } else {
            pacer.visible(&[], now, |_| unreachable!());
        }
        let (hidden_turns, visible_turns) = paginate_turns(&turns, visible_turn_limit);
        let last_turn_id = visible_turns.last().map(|t| t.id().to_owned());
        let last_user_prompt: Option<SharedString> = combined_messages
            .iter()
            .rev()
            .find(|m| m.role == crate::models::ChatRole::User && turn_senders(&m.content).is_none())
            .map(|m| SharedString::from(m.content.clone()));
        let agent_notes = group_agent_notes_by_turn_index(visible_turns, team_activity, main_id);

        if hidden_turns > 0 || has_older_server {
            rows.push(TranscriptRow::LoadOlder { hidden_turns });
            keys.push(format!("load-older:{hidden_turns}"));
        }
        let mut prev_day: Option<String> = None;
        let mut prev_sender: Option<&'static str> = None;
        let mut prev_created_at: Option<&str> = None;
        for (ix, turn) in visible_turns.iter().enumerate() {
            let day = format_day_label_with_today(turn.created_at(), today);
            let show_day = day.is_some() && day != prev_day;
            let emit_day_if_needed =
                |rows: &mut Vec<TranscriptRow>,
                 keys: &mut Vec<String>,
                 prev_day: &mut Option<String>,
                 prev_sender: &mut Option<&'static str>,
                 prev_created_at: &mut Option<&str>| {
                    if let Some(label) = day.clone() {
                        if show_day {
                            keys.push(format!("day:{label}"));
                            rows.push(TranscriptRow::DayDivider(SharedString::from(label.clone())));
                            *prev_sender = None;
                            *prev_created_at = None;
                        }
                        *prev_day = Some(label);
                    }
                };
            match turn {
                // A bot's message that woke Dino reads as a note of who sent it; a wake-up
                // by the app itself (a retry, a routine, a trigger) shows nothing.
                TranscriptTurn::User(msg) if let Some(senders) = turn_senders(&msg.content) => {
                    if !senders.is_empty() {
                        emit_day_if_needed(
                            &mut rows,
                            &mut keys,
                            &mut prev_day,
                            &mut prev_sender,
                            &mut prev_created_at,
                        );
                        let exchanges = senders
                            .iter()
                            .map(|sender| TeamExchange {
                                id: format!("{}:{sender}", msg.id),
                                from: sender.clone(),
                                to: main_bot.to_owned(),
                                text: wake_preview(
                                    sender,
                                    msg.created_at.as_deref(),
                                    team_activity,
                                    main_id,
                                    &mut shown_wakes,
                                ),
                                at: msg.created_at.clone(),
                            })
                            .collect();
                        keys.push(format!("from:{}", msg.id));
                        rows.push(TranscriptRow::TeamNote {
                            activity: main_team_activity(exchanges, main_id),
                            extra_top: NOTE_EXTRA,
                        });
                        prev_sender = None;
                        prev_created_at = None;
                    }
                }
                TranscriptTurn::User(msg) => {
                    emit_day_if_needed(
                        &mut rows,
                        &mut keys,
                        &mut prev_day,
                        &mut prev_sender,
                        &mut prev_created_at,
                    );
                    let curr_created_at = msg.created_at.as_deref();
                    let compact = !show_day
                        && should_group_consecutive(
                            prev_sender == Some("operator"),
                            prev_created_at,
                            curr_created_at,
                        );
                    let extra_top = if !compact && prev_sender.is_some() {
                        SENDER_CHANGE_EXTRA
                    } else {
                        px(0.0)
                    };
                    let trace_id = msg.trace_id.clone().filter(|_| developer_mode);
                    let trace_element_id = trace_id
                        .as_ref()
                        .map(|_| SharedString::from(format!("trace-user-{}", msg.id)));
                    keys.push(format!("user:{}", msg.id));
                    rows.push(TranscriptRow::MainUserTurn {
                        content: SharedString::from(msg.content.clone()),
                        content_len: msg.content.len(),
                        id: msg.id.clone(),
                        created_at: msg.created_at.clone(),
                        compact,
                        trace_id,
                        trace_element_id,
                        extra_top,
                    });
                    prev_sender = Some("operator");
                    prev_created_at = curr_created_at;
                }
                TranscriptTurn::Agent(agent_turn) => {
                    let is_last = last_turn_id.as_deref() == Some(agent_turn.id.as_str());
                    let has_text = agent_turn.has_reply_text();
                    let allow_retry =
                        !is_live && is_last && last_user_prompt.is_some() && !has_text;
                    let trace_id = developer_mode
                        .then(|| {
                            agent_turn
                                .replies
                                .iter()
                                .rev()
                                .find_map(|m| m.trace_id.clone())
                        })
                        .flatten();
                    if has_text || allow_retry || trace_id.is_some() {
                        emit_day_if_needed(
                            &mut rows,
                            &mut keys,
                            &mut prev_day,
                            &mut prev_sender,
                            &mut prev_created_at,
                        );
                        let curr_created_at = agent_turn.created_at.as_deref();
                        let compact = !show_day
                            && should_group_consecutive(
                                prev_sender == Some("agent"),
                                prev_created_at,
                                curr_created_at,
                            );
                        let extra_top = if !compact && prev_sender.is_some() {
                            SENDER_CHANGE_EXTRA
                        } else {
                            px(0.0)
                        };
                        let turn_id = &agent_turn.id;
                        let replies: Vec<RenderedReply> = agent_turn
                            .replies
                            .iter()
                            .zip(agent_turn.reply_markdowns.iter())
                            .enumerate()
                            .map(|(reply_ix, (msg, markdown))| {
                                let msg_key = if msg.id.is_empty() {
                                    format!("{turn_id}-reply-{reply_ix}")
                                } else {
                                    msg.id.clone()
                                };
                                let ui_widgets = msg
                                    .rich_content
                                    .as_ref()
                                    .map(|rich| rich.ui_widgets())
                                    .unwrap_or_default();
                                RenderedReply {
                                    element_id: SharedString::from(format!("md-{msg_key}")),
                                    copy_prefix: SharedString::from(format!("copy-code-{msg_key}")),
                                    bubbles: Arc::new(segment_message_bubbles(markdown.as_ref())),
                                    markdown: markdown.clone(),
                                    ui_widgets,
                                }
                            })
                            .collect();
                        let trace_element_id = trace_id
                            .as_ref()
                            .map(|_| SharedString::from(format!("trace-turn-{turn_id}")));
                        keys.push(format!("agent:{turn_id}"));
                        rows.push(TranscriptRow::MainAgentTurn {
                            turn_id: turn_id.clone(),
                            replies,
                            combined_text_len: agent_turn.combined_text_len(),
                            created_at: curr_created_at.map(str::to_owned),
                            compact,
                            live: is_live && is_last,
                            show_retry: !is_live && is_last,
                            allow_retry,
                            retry_element_id: SharedString::from(format!("retry-turn-{turn_id}")),
                            last_user_prompt: last_user_prompt.clone(),
                            trace_id,
                            trace_element_id,
                            team: None,
                            extra_top,
                        });
                        prev_sender = Some("agent");
                        prev_created_at = curr_created_at;
                    }
                }
            }
            if let Some(groups) = agent_notes.get(&ix) {
                for group in groups {
                    let exchanges = group
                        .messages
                        .iter()
                        .map(TeamExchange::from_team_message)
                        .collect();
                    keys.push(format!("note:{}", group.id));
                    rows.push(TranscriptRow::TeamNote {
                        activity: main_team_activity(exchanges, main_id),
                        extra_top: NOTE_EXTRA,
                    });
                    prev_sender = None;
                    prev_created_at = None;
                }
            }
        }
    } else {
        let mut prev_day: Option<String> = None;
        let mut prev_side: Option<&'static str> = None;
        let mut prev_created_at: Option<&str> = None;
        let items = visible_peer_chat_messages(direct_messages);
        let start = items
            .iter()
            .rposition(|m| m.to_agent == active_bot.id && is_human(&m.from_agent))
            .map_or(0, |i| i + 1);
        let replies: Vec<_> = items
            .iter()
            .enumerate()
            .skip(start)
            .filter(|(_, m)| m.from_agent == active_bot.id && is_human(&m.to_agent))
            .collect();
        let ids: Vec<_> = replies.iter().map(|(_, m)| m.id.as_str()).collect();
        let shown = pacer.visible(&ids, std::time::Instant::now(), |i| {
            replies[i].1.content.clone()
        });
        let end = replies.get(shown).map_or(items.len(), |(ix, _)| *ix);
        for &item in &items[..end] {
            let day = format_day_label_with_today(Some(item.created_at.as_str()), today);
            let show_day = day.is_some() && day != prev_day;
            if let Some(label) = day {
                if show_day {
                    keys.push(format!("day:{label}"));
                    rows.push(TranscriptRow::DayDivider(SharedString::from(label.clone())));
                    prev_side = None;
                    prev_created_at = None;
                }
                prev_day = Some(label);
            }
            let from_this_bot = item.from_agent == active_bot.id;
            let to_this_bot = item.to_agent == active_bot.id;
            let is_operator_side = to_this_bot && is_human(&item.from_agent);
            let is_direct_reply = from_this_bot && is_human(&item.to_agent);
            if !is_operator_side && !is_direct_reply {
                keys.push(format!("peer-note:{}", item.id));
                rows.push(TranscriptRow::TeamNote {
                    activity: team_activity_for(
                        vec![TeamExchange::from_team_message(item)],
                        &active_bot.id,
                        |id| id == active_bot.id,
                        main_id,
                    ),
                    extra_top: NOTE_EXTRA,
                });
                prev_side = Some("handoff");
                prev_created_at = None;
            } else if is_operator_side {
                let compact = !show_day
                    && should_group_consecutive(
                        prev_side == Some("operator"),
                        prev_created_at,
                        Some(item.created_at.as_str()),
                    );
                let extra_top = if !compact && prev_side.is_some() {
                    SENDER_CHANGE_EXTRA
                } else {
                    px(0.0)
                };
                keys.push(format!("peer-op:{}", item.id));
                rows.push(TranscriptRow::PeerOperatorMessage {
                    id: item.id.clone(),
                    content: SharedString::from(item.content.clone()),
                    content_len: item.content.len(),
                    created_at: Some(item.created_at.clone()),
                    compact,
                    extra_top,
                });
                prev_side = Some("operator");
                prev_created_at = Some(item.created_at.as_str());
            } else {
                let compact = !show_day
                    && should_group_consecutive(
                        prev_side == Some("bot"),
                        prev_created_at,
                        Some(item.created_at.as_str()),
                    );
                let extra_top = if !compact && prev_side.is_some() {
                    SENDER_CHANGE_EXTRA
                } else {
                    px(0.0)
                };
                let ui_widgets = item
                    .rich_content
                    .as_ref()
                    .map(|rich| rich.ui_widgets())
                    .unwrap_or_default();
                let peer_markdown = if ui_widgets.is_empty() {
                    item.content.clone()
                } else {
                    item.rich_content
                        .as_ref()
                        .and_then(|rich| rich.markdown())
                        .unwrap_or_default()
                };
                keys.push(format!("peer-bot:{}", item.id));
                rows.push(TranscriptRow::PeerBotReply {
                    id: item.id.clone(),
                    element_id: SharedString::from(format!("md-{}", item.id)),
                    copy_prefix: SharedString::from(format!("copy-code-{}", item.id)),
                    content_len: peer_markdown.len(),
                    bubbles: Arc::new(segment_message_bubbles(&peer_markdown)),
                    content: SharedString::from(peer_markdown),
                    created_at: Some(item.created_at.clone()),
                    compact,
                    ui_widgets,
                    team: None,
                    extra_top,
                });
                prev_side = Some("bot");
                prev_created_at = Some(item.created_at.as_str());
            }
        }
    }
    // Keep unused live-draft/working args acknowledged; the view places activity after the final row.
    let _ = (active_run, live_draft, bot_is_working);
    if active_bot.is_main && active_run.is_some_and(|r| r.is_failed()) {
        keys.push(format!(
            "failed-run:{}",
            active_run.map(|r| r.id.as_str()).unwrap_or_default()
        ));
        rows.push(TranscriptRow::FailedRun {
            error: active_run.and_then(|r| r.error.clone()),
            extra_top: SENDER_CHANGE_EXTRA,
        });
    }
    for (ix, req) in pending_requests.iter().enumerate() {
        keys.push(format!("req:{}", req.request_id));
        rows.push(TranscriptRow::PendingInputRequest {
            request: Box::new(req.clone()),
            primary: ix == 0,
            extra_top: SENDER_CHANGE_EXTRA,
        });
    }

    let (mut rows, keys) = fold_team_notes(rows, keys);

    // A note belongs to the bubble it introduces: the row after it sits close.
    for ix in 1..rows.len() {
        if rows[ix - 1].is_note()
            && let Some(extra) = rows[ix].extra_top_mut()
        {
            *extra = AFTER_NOTE_EXTRA;
        }
    }

    let mut hasher = DefaultHasher::new();
    if let Some(last) = rows.last() {
        hash_row_tail(last, &mut hasher);
    }
    if rows.len() >= 2 {
        hash_row_tail(&rows[rows.len() - 2], &mut hasher);
    }
    agents.len().hash(&mut hasher);
    if !active_bot.is_main
        && bot_is_working
        && let Some(agent) = agents.iter().find(|a| a.matches_id(&active_bot.id))
    {
        agent.current_step.hash(&mut hasher);
        agent.activity.hash(&mut hasher);
        agent.mood.hash(&mut hasher);
    }

    TranscriptPlan {
        rows,
        keys,
        tail_fp: hasher.finish(),
    }
}

/// A team line in Dino's chat: Dino itself is left out of the names.
fn main_team_activity(exchanges: Vec<TeamExchange>, main_id: Option<&str>) -> TeamActivity {
    team_activity_for(
        exchanges,
        main_id.unwrap_or("main"),
        |id| is_main_actor(id, main_id),
        main_id,
    )
}

/// The bots a stretch names, in the order they first took part, leaving out the chat's own
/// bot and people. Dino reads as one bot under its id or `main`.
fn team_activity_for(
    exchanges: Vec<TeamExchange>,
    chat_bot: &str,
    is_chat_bot: impl Fn(&str) -> bool,
    main_id: Option<&str>,
) -> TeamActivity {
    let mut bots: Vec<String> = Vec::new();
    for exchange in &exchanges {
        for party in [exchange.from.as_str(), exchange.to.as_str()] {
            if is_chat_bot(party) || is_human(party) {
                continue;
            }
            let party = if is_main_actor(party, main_id) {
                main_id.unwrap_or("main")
            } else {
                party
            };
            if !bots.iter().any(|known| known == party) {
                bots.push(party.to_owned());
            }
        }
    }
    TeamActivity {
        exchanges,
        bots,
        chat_bot: chat_bot.to_owned(),
    }
}

/// The text of the message from `sender` that started a turn of Dino's: the latest one it sent
/// Dino at or before the turn that no earlier turn showed, when the loaded team activity still
/// holds it.
fn wake_preview(
    sender: &str,
    turn_at: Option<&str>,
    team_activity: &[TeamMessage],
    main_id: Option<&str>,
    shown: &mut HashSet<String>,
) -> Option<String> {
    let turn_ms = parse_timestamp_ms(turn_at)?;
    let (_, item) = team_activity
        .iter()
        .filter(|item| item.from_agent == sender && is_main_actor(&item.to_agent, main_id))
        .filter(|item| !shown.contains(&item.id))
        .filter_map(|item| Some((parse_timestamp_ms(Some(item.created_at.as_str()))?, item)))
        .filter(|(ms, _)| *ms <= turn_ms)
        .max_by_key(|(ms, _)| *ms)?;
    shown.insert(item.id.clone());
    one_line(&item.content)
}

/// One line per stretch of team messages between two messages, never one per message. A
/// stretch the chat bot's reply follows moves into that reply's header, which then always
/// shows; any other stretch stays a line of its own, keyed by its first note so it keeps its
/// place in the list.
fn fold_team_notes(
    rows: Vec<TranscriptRow>,
    keys: Vec<String>,
) -> (Vec<TranscriptRow>, Vec<String>) {
    let mut out_rows: Vec<TranscriptRow> = Vec::with_capacity(rows.len());
    let mut out_keys: Vec<String> = Vec::with_capacity(keys.len());
    let mut pending: Option<(TeamActivity, String)> = None;
    for (mut row, key) in rows.into_iter().zip(keys) {
        if let TranscriptRow::TeamNote { activity, .. } = row {
            match pending.as_mut() {
                Some((stretch, _)) => stretch.absorb(activity),
                None => pending = Some((activity, key)),
            }
            continue;
        }
        if let Some((activity, note_key)) = pending.take() {
            let after_message = out_rows.last().is_some_and(TranscriptRow::is_message);
            match row.reply_team_slot() {
                Some((team, compact, extra_top)) => {
                    *team = Some(activity);
                    *compact = false;
                    *extra_top = if after_message {
                        SENDER_CHANGE_EXTRA
                    } else {
                        px(0.0)
                    };
                }
                None => {
                    out_rows.push(TranscriptRow::TeamNote {
                        activity,
                        extra_top: NOTE_EXTRA,
                    });
                    out_keys.push(note_key);
                }
            }
        }
        out_rows.push(row);
        out_keys.push(key);
    }
    if let Some((activity, note_key)) = pending {
        out_rows.push(TranscriptRow::TeamNote {
            activity,
            extra_top: NOTE_EXTRA,
        });
        out_keys.push(note_key);
    }
    (out_rows, out_keys)
}

fn hash_team(team: Option<&TeamActivity>, hasher: &mut DefaultHasher) {
    if let Some(team) = team {
        team.key().hash(hasher);
        team.exchanges.len().hash(hasher);
        team.bots.hash(hasher);
    }
}

fn hash_row_tail(row: &TranscriptRow, hasher: &mut DefaultHasher) {
    match row {
        TranscriptRow::MainAgentTurn {
            turn_id,
            combined_text_len,
            replies,
            compact,
            live,
            show_retry,
            team,
            ..
        } => {
            turn_id.hash(hasher);
            combined_text_len.hash(hasher);
            replies.len().hash(hasher);
            for r in replies {
                r.ui_widgets.len().hash(hasher);
            }
            compact.hash(hasher);
            live.hash(hasher);
            show_retry.hash(hasher);
            hash_team(team.as_ref(), hasher);
        }
        TranscriptRow::MainUserTurn {
            id,
            content_len,
            compact,
            trace_id,
            ..
        } => {
            id.hash(hasher);
            content_len.hash(hasher);
            compact.hash(hasher);
            trace_id.is_some().hash(hasher);
        }
        TranscriptRow::FailedRun { error, .. } => {
            error.hash(hasher);
        }
        TranscriptRow::PeerOperatorMessage {
            id,
            content_len,
            compact,
            ..
        } => {
            id.hash(hasher);
            content_len.hash(hasher);
            compact.hash(hasher);
        }
        TranscriptRow::PeerBotReply {
            id,
            content_len,
            compact,
            ui_widgets,
            team,
            ..
        } => {
            id.hash(hasher);
            content_len.hash(hasher);
            compact.hash(hasher);
            ui_widgets.len().hash(hasher);
            hash_team(team.as_ref(), hasher);
        }
        TranscriptRow::TeamNote { activity, .. } => hash_team(Some(activity), hasher),
        TranscriptRow::PendingInputRequest {
            request, primary, ..
        } => {
            request.request_id.hash(hasher);
            primary.hash(hasher);
        }
        _ => {}
    }
}

/// A reply's team line: the summary for its header, and its messages under the header once
/// opened.
fn render_reply_team(
    team: Option<&TeamActivity>,
    view: &ChatView,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> (Option<AnyElement>, Option<AnyElement>) {
    let Some(team) = team else {
        return (None, None);
    };
    let open = view.team_lines_open.contains(team.key());
    let summary = render_team_summary(
        SharedString::from(format!("team-reply-{}", team.key())),
        team,
        open,
        agents,
        rush,
        cx,
    );
    let messages = open.then(|| render_team_exchanges(team, agents, rush, cx));
    (Some(summary), messages)
}

#[allow(clippy::too_many_arguments)]
fn render_transcript_row(
    row: &TranscriptRow,
    starts_group: bool,
    padding: Pixels,
    ix: usize,
    agents: &[AgentSummary],
    view: &ChatView,
    md_style: TextViewStyle,
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let inner = match row {
        TranscriptRow::LoadOlder { hidden_turns } => {
            let label = if *hidden_turns > 0 {
                format!("Show Earlier Turns ({hidden_turns})")
            } else {
                "Show Earlier Turns".to_owned()
            };
            h_flex()
                .w_full()
                .justify_center()
                .child(
                    ghost_button("chat-load-older")
                        .label(label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_older_history(cx);
                        })),
                )
                .into_any_element()
        }
        TranscriptRow::DayDivider(day) => render_day_divider(day.clone(), rush),
        TranscriptRow::MainUserTurn {
            id,
            content,
            created_at,
            compact,
            trace_id,
            trace_element_id,
            ..
        } => {
            let plain = crate::models::spaces::tags_as_text(content);
            let copy_text = parse_operator_message(&plain).text;
            let mut actions = Vec::new();
            let copy = (!copy_text.trim().is_empty()).then(|| copy_text.clone());
            if !copy_text.trim().is_empty() {
                actions.push(copy_action_button(
                    SharedString::from(format!("copy-main-user-{id}")),
                    copy_text,
                ));
            }
            if let Some((trace, el_id)) = trace_id.as_ref().zip(trace_element_id.as_ref()) {
                actions.push(trace_button_id(el_id.clone(), trace.clone(), cx));
            }
            SlackMessageRow::new(
                SharedString::from(format!("slack-main-user-{id}")),
                MessageAuthor {
                    avatar: operator_avatar(rush, cx),
                    name: "You".into(),
                    name_muted: false,
                    badge: None,
                },
                render_direct_operator_message(
                    SharedString::from(format!("main-user-msg-{id}")),
                    content.clone(),
                    false,
                    rush,
                ),
                rush,
            )
            .in_thread(view.is_thread().then_some(ThreadSide::User))
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .actions(actions)
            .menu(message_menu(copy, Vec::new()), false)
            .into_any_element()
        }
        TranscriptRow::MainAgentTurn {
            turn_id,
            replies,
            created_at,
            compact,
            allow_retry,
            retry_element_id,
            last_user_prompt,
            trace_id,
            trace_element_id,
            team,
            ..
        } => {
            let main_agent = agents.iter().find(|a| a.is_main());
            let main_id = main_agent.map(|a| a.id.as_str()).unwrap_or("main");
            let main_name = crate::models::agent_display_name(main_id, agents).to_owned();
            let copy_text = replies
                .iter()
                .map(|r| r.markdown.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            let mut actions = Vec::new();
            let copy = (!copy_text.is_empty()).then(|| copy_text.clone());
            if !copy_text.is_empty() {
                actions.push(copy_action_button(
                    SharedString::from(format!("copy-main-agent-{turn_id}")),
                    copy_text,
                ));
            }
            let mut parts = Vec::new();
            for reply in replies {
                parts.extend(reply.bubbles.iter().filter_map(part_actions));
                parts.extend(reply.ui_widgets.iter().map(|widget| {
                    widget_actions(
                        widget,
                        view.widget_code_views.contains(&widget.id),
                        cx.entity(),
                    )
                }));
            }
            let more = !parts.is_empty();
            if let Some((trace, el_id)) = trace_id.as_ref().zip(trace_element_id.as_ref()) {
                actions.push(trace_button_id(el_id.clone(), trace.clone(), cx));
            }
            let body = render_agent_turn(
                replies,
                &view.widget_code_views,
                *allow_retry,
                retry_element_id.clone(),
                last_user_prompt.as_ref(),
                md_style,
                rush,
                cx,
            );
            let (team_summary, team_open) =
                render_reply_team(team.as_ref(), view, agents, rush, cx);
            SlackMessageRow::new(
                SharedString::from(format!("slack-main-agent-{turn_id}")),
                MessageAuthor {
                    avatar: bot_message_avatar(main_agent, main_id, cx),
                    name: main_name.into(),
                    name_muted: false,
                    badge: None,
                },
                body,
                rush,
            )
            .in_thread(view.is_thread().then_some(ThreadSide::Bot))
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .header_aside(team_summary)
            .meta_line(team_open)
            .actions(actions)
            .menu(message_menu(copy, parts), more)
            .into_any_element()
        }
        TranscriptRow::TeamNote { activity, .. } => render_team_note(
            activity,
            view.team_lines_open.contains(activity.key()),
            agents,
            rush,
            cx,
        ),
        TranscriptRow::PeerOperatorMessage {
            id,
            content,
            created_at,
            compact,
            ..
        } => {
            let plain = crate::models::spaces::tags_as_text(content);
            let copy_text = parse_operator_message(&plain).text;
            let mut actions = Vec::new();
            let copy = (!copy_text.trim().is_empty()).then(|| copy_text.clone());
            if !copy_text.trim().is_empty() {
                actions.push(copy_action_button(
                    SharedString::from(format!("copy-peer-op-{id}")),
                    copy_text,
                ));
            }
            SlackMessageRow::new(
                SharedString::from(format!("slack-peer-op-{id}")),
                MessageAuthor {
                    avatar: operator_avatar(rush, cx),
                    name: "You".into(),
                    name_muted: false,
                    badge: None,
                },
                render_direct_operator_message(
                    SharedString::from(format!("peer-op-msg-{id}")),
                    content.clone(),
                    false,
                    rush,
                ),
                rush,
            )
            .in_thread(view.is_thread().then_some(ThreadSide::User))
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .actions(actions)
            .menu(message_menu(copy, Vec::new()), false)
            .into_any_element()
        }
        TranscriptRow::PeerBotReply {
            id,
            element_id,
            copy_prefix,
            content,
            bubbles,
            created_at,
            compact,
            ui_widgets,
            team,
            ..
        } => {
            let active_bot_id = view
                .app_state()
                .read(cx)
                .active_bot_id
                .clone()
                .unwrap_or_default();
            let peer_agent = agents.iter().find(|a| a.matches_id(&active_bot_id));
            let peer_name = crate::models::agent_display_name(&active_bot_id, agents).to_owned();
            let mut actions = Vec::new();
            let copy = (!content.trim().is_empty()).then(|| content.to_string());
            if !content.trim().is_empty() {
                actions.push(copy_action_button(
                    SharedString::from(format!("copy-peer-bot-{id}")),
                    content.to_string(),
                ));
            }
            let mut parts: Vec<_> = bubbles.iter().filter_map(part_actions).collect();
            parts.extend(ui_widgets.iter().map(|widget| {
                widget_actions(
                    widget,
                    view.widget_code_views.contains(&widget.id),
                    cx.entity(),
                )
            }));
            let more = !parts.is_empty();
            let body = render_peer_bot_reply(
                element_id.clone(),
                copy_prefix.clone(),
                bubbles,
                ui_widgets,
                &view.widget_code_views,
                rush,
                md_style,
                cx,
            );
            let (team_summary, team_open) =
                render_reply_team(team.as_ref(), view, agents, rush, cx);
            SlackMessageRow::new(
                SharedString::from(format!("slack-peer-bot-{id}")),
                MessageAuthor {
                    avatar: bot_message_avatar(peer_agent, &active_bot_id, cx),
                    name: peer_name.into(),
                    name_muted: false,
                    badge: None,
                },
                body,
                rush,
            )
            .in_thread(view.is_thread().then_some(ThreadSide::Bot))
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .header_aside(team_summary)
            .meta_line(team_open)
            .actions(actions)
            .menu(message_menu(copy, parts), more)
            .into_any_element()
        }
        TranscriptRow::FailedRun { error, .. } => render_failed_run_notice(error.as_deref(), rush),
        TranscriptRow::PendingInputRequest {
            request, primary, ..
        } => render_pending_input_request(view, request, *primary, rush, cx),
    };

    let top_pad = if ix == 0 {
        if rush.native_toolbar || view.is_thread() {
            padding
        } else {
            WINDOW_HEADER_HEIGHT + padding
        }
    } else if view.is_thread() {
        px(if starts_group { 16. } else { 6. })
    } else if starts_group {
        MESSAGE_GROUP_GAP
    } else {
        SAME_SENDER_GAP + row.extra_top()
    };

    let row_el = v_flex()
        .w_full()
        .px(padding)
        .pt(top_pad)
        .child(v_flex().w_full().min_w_0().child(inner))
        .into_any_element();

    let key = view.transcript_row_keys.get(ix).map(String::as_str);
    let now = std::time::Instant::now();
    match (key, EnterMotion::for_row(row)) {
        (Some(key), Some(motion)) => match view.transcript_entering.entry(key, now) {
            Some(entry) => animate_enter(row_el, entry, motion, now, window, cx),
            None => row_el,
        },
        _ => row_el,
    }
}

/// Whether the newest message in the chat is this run's own: then its status row stays hidden
/// under it until the bot starts its next tool.
pub(crate) fn is_peer_working(
    active_bot_id: &str,
    active_agent: Option<&AgentSummary>,
    direct_messages: &[TeamMessage],
) -> bool {
    active_agent.is_some_and(|a| {
        matches!(
            a.mood,
            AgentMood::Focused
                | AgentMood::Researching
                | AgentMood::Collaborating
                | AgentMood::WaitingApproval
        )
    }) || direct_messages.iter().any(|m| {
        m.to_agent == active_bot_id && matches!(m.state.as_str(), "pending" | "processing")
    })
}

pub(crate) fn run_just_spoke(run: &ConversationRun, messages: &[ChatMessage]) -> bool {
    let has_tool = run
        .active_tool
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty());
    if has_tool || run.current_step().is_some() {
        return false;
    }
    let Some(run_trace) = run.trace_id.as_deref() else {
        return false;
    };
    messages
        .iter()
        .rev()
        .find(|m| {
            m.role != ChatRole::Tool && !(m.role == ChatRole::Assistant && m.tool_calls.is_some())
        })
        .is_some_and(|m| {
            !m.id.starts_with("notification:")
                && m.role == ChatRole::Assistant
                && m.trace_id.as_deref() == Some(run_trace)
                && !m.display_content().trim().is_empty()
        })
}

pub(crate) fn should_show_active_run_bubble(
    is_main: bool,
    active_run: Option<&ConversationRun>,
    has_pending_requests: bool,
) -> bool {
    is_main && !has_pending_requests && active_run.is_some_and(ConversationRun::is_active)
}

pub(crate) fn render_day_divider(label: SharedString, rush: RushTheme) -> AnyElement {
    let rule = || div().flex_1().h(px(1.0)).bg(rush.hair);
    h_flex()
        .w_full()
        .items_center()
        .gap_3()
        .px_2p5()
        .pt_3()
        .pb_2()
        .child(rule())
        .child(
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(label),
        )
        .child(rule())
        .into_any_element()
}

/// Matches the empty-state provider onboarding condition in [`render_transcript_area`] without
/// invoking transcript layout.
pub(crate) fn is_provider_in_center(app_state: &crate::state::AppState) -> bool {
    if !app_state.needs_model_provider()
        || app_state.awaiting_first_answer(app_state.chat_history_loaded())
    {
        return false;
    }
    let bot_options = build_bot_options(&app_state.agents);
    let active_bot = active_bot_option(&bot_options, app_state.active_bot_id.as_deref());
    let pending_requests = app_state.selected_input_requests();
    if active_bot.is_main {
        let active_run = app_state
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref());
        let is_live = active_run.is_some_and(ConversationRun::is_active);
        let has_live_draft = app_state
            .live_draft
            .as_ref()
            .is_some_and(|d| !d.text.is_empty() || !d.thinking.is_empty());
        app_state.messages.is_empty() && pending_requests.is_empty() && !is_live && !has_live_draft
    } else {
        let active_agent = app_state
            .agents
            .iter()
            .find(|a| a.matches_id(&active_bot.id));
        let bot_is_working =
            is_peer_working(&active_bot.id, active_agent, &app_state.direct_bot_messages);
        visible_peer_chat_messages(&app_state.direct_bot_messages).is_empty()
            && pending_requests.is_empty()
            && !bot_is_working
    }
}

/// Returns the transcript and whether it already contains the provider action.
pub fn render_transcript_area(
    view: &mut ChatView,
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> (AnyElement, bool) {
    let rush = *cx.rush_theme();
    let padding = view.content_padding(window);
    let smooth_composer_height =
        if view.composer_height > px(0.0) && crate::theme::motion_allowed(cx) {
            px(gpui_base::motion::transition(
                "chat-composer-box-height",
                f32::from(view.composer_height),
                crate::theme::ease_out(crate::theme::MOTION_PANEL),
                window,
                cx,
            ))
        } else {
            view.composer_height
        };
    let pinned_height = if view.follow_tail {
        px(0.0)
    } else {
        view.status_height
    };
    let composer_inset = smooth_composer_height + pinned_height + padding;
    let visible_turn_limit = view.visible_turn_limit();
    let (
        cache_key,
        active_bot,
        active_agent,
        active_run,
        bot_is_working,
        is_empty,
        pending_requests,
        agents_snapshot,
    ) = {
        let app_state = view.app_state().read(cx);
        let active_conversation_id = app_state.active_conversation_id.clone();
        let developer_mode = app_state.developer_mode;
        let bot_options = build_bot_options(&app_state.agents);
        let active_bot = active_bot_option(&bot_options, app_state.active_bot_id.as_deref());
        let active_agent = app_state
            .agents
            .iter()
            .find(|a| a.matches_id(&active_bot.id))
            .cloned();
        let active_run = app_state
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.clone());
        let pending_requests = app_state.selected_input_requests().to_vec();
        let is_live =
            active_bot.is_main && active_run.as_ref().is_some_and(ConversationRun::is_active);
        let has_live_draft = active_bot.is_main
            && app_state
                .live_draft
                .as_ref()
                .is_some_and(|d| !d.text.is_empty() || !d.thinking.is_empty());
        let bot_is_working = !active_bot.is_main
            && is_peer_working(
                &active_bot.id,
                active_agent.as_ref(),
                &app_state.direct_bot_messages,
            );
        let is_empty = if active_bot.is_main {
            app_state.messages.is_empty()
                && pending_requests.is_empty()
                && !is_live
                && !has_live_draft
        } else {
            visible_peer_chat_messages(&app_state.direct_bot_messages).is_empty()
                && pending_requests.is_empty()
                && !bot_is_working
        };
        let key = TranscriptCacheKey {
            conversation_id: active_conversation_id,
            active_bot_id: app_state.active_bot_id.clone(),
            developer_mode,
            visible_turn_limit,
            messages_version: app_state.messages_version,
            agents_version: app_state.agents_version,
            activity_version: app_state.activity_version,
            direct_messages_version: app_state.direct_messages_version,
            conv_state_version: app_state.conv_state_version,
            live_draft_version: app_state.live_draft_version,
            connection_generation: app_state.connection_generation,
            has_older_messages: app_state.has_older_messages,
            messages_ptr: Arc::as_ptr(&app_state.messages) as usize,
            messages_len: app_state.messages.len(),
            agents_len: app_state.agents.len(),
            activity_len: app_state.team_activity.len(),
            direct_len: app_state.direct_bot_messages.len(),
        };
        let agents_version_key = (app_state.agents_version, app_state.agents.len());
        let agents_snapshot = if view.transcript_agents_version != Some(agents_version_key) {
            Some((agents_version_key, Arc::new(app_state.agents.clone())))
        } else {
            None
        };
        (
            key,
            active_bot,
            active_agent,
            active_run,
            bot_is_working,
            is_empty,
            pending_requests,
            agents_snapshot,
        )
    };

    if let Some((version_key, arc)) = agents_snapshot {
        view.transcript_agents_version = Some(version_key);
        view.transcript_agents = arc;
    }

    let header_end = crate::shell::row_end(px(16.0), view.inspector_share);
    // As much on both sides, so the pill stays over the middle of the chat.
    let header_lead = crate::shell::row_start(header_end, view.app_state().read(cx), window);
    let header = render_transcript_header(
        view,
        active_agent.as_ref(),
        &active_bot.id,
        &active_bot.name,
        if active_bot.is_main {
            active_run.as_ref()
        } else {
            None
        },
        header_lead,
        header_end,
        rush,
        cx,
    );

    let history_pending = {
        let state = view.app_state().read(cx);
        state.awaiting_first_answer(state.chat_history_loaded())
    };
    if is_empty {
        view.reply_timer = None;
        view.reply_pacer = ReplyPacer::default();
        if view.app_state().read(cx).chat_history_loaded() {
            view.reply_pacer
                .visible(&[], std::time::Instant::now(), |_| unreachable!());
        }
    }
    if is_empty && history_pending {
        view.transcript_cache_key = Some(cache_key);
        if !view.transcript_rows.is_empty() {
            view.transcript_rows = Arc::new(Vec::new());
            view.transcript_row_keys.clear();
            view.transcript_tail_fp = 0;
            view.transcript_list.reset(0);
        }
        return (
            v_flex()
                .size_full()
                .pb(composer_inset)
                .child(header)
                .child(render_history_skeleton(padding, rush, cx))
                .into_any_element(),
            false,
        );
    }

    if is_empty {
        if view.app_state().read(cx).chat_history_loaded() {
            let sync_key = format!("{}:{}", cache_key.conversation_id, active_bot.id);
            if view.transcript_sync_key != sync_key {
                view.transcript_sync_key = sync_key;
                view.transcript_entering.clear();
            }
        }
        view.transcript_cache_key = Some(cache_key);
        if !view.transcript_rows.is_empty() {
            view.transcript_rows = Arc::new(Vec::new());
            view.transcript_row_keys.clear();
            view.transcript_tail_fp = 0;
            view.transcript_list.reset(0);
        }
        let needs_provider = view.app_state().read(cx).needs_model_provider();
        return (
            v_flex()
                .size_full()
                .pb(if needs_provider {
                    padding
                } else {
                    composer_inset
                })
                .child(header)
                .child(render_empty_state(
                    view,
                    &active_bot,
                    active_agent.as_ref(),
                    padding,
                    needs_provider,
                    cx,
                ))
                .into_any_element(),
            needs_provider,
        );
    }

    if view.transcript_cache_key.as_ref() != Some(&cache_key) {
        let sync_key = format!("{}:{}", cache_key.conversation_id, active_bot.id);
        let prior = view.reply_pacer.last_visible.clone();
        let mut pacer = if view.transcript_sync_key == sync_key
            && view.app_state().read(cx).chat_history_loaded()
        {
            std::mem::take(&mut view.reply_pacer)
        } else {
            ReplyPacer::default()
        };
        let plan = {
            let app_state = view.app_state().read(cx);
            let messages = Arc::clone(&app_state.messages);
            let agents = Arc::clone(&view.transcript_agents);
            build_transcript_plan_with_older(
                &active_bot,
                &messages,
                &app_state.direct_bot_messages,
                &app_state.team_activity,
                &agents,
                active_run.as_ref(),
                app_state.live_draft.as_ref(),
                &pending_requests,
                visible_turn_limit,
                bot_is_working,
                cache_key.developer_mode,
                cache_key.has_older_messages,
                &mut pacer,
            )
        };
        view.reply_timer = pacer.wake_at.map(|at| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(at.saturating_duration_since(std::time::Instant::now()))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    view.transcript_cache_key = None;
                    cx.notify();
                });
            })
        });
        if prior != pacer.last_visible {
            // The sidebar may have painted before this transcript in the same frame.
            let chat = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(chat));
        }
        if let Some((id, markdown)) = pacer.upcoming.take() {
            super::bubbles::preload_reply(&id, &markdown, window, cx);
        }
        view.reply_pacer = pacer;

        if view.transcript_sync_key != sync_key {
            view.transcript_sync_key = sync_key;
            // A conversation switch shows history as it is: nothing enters.
            view.transcript_entering.clear();
            view.transcript_list.reset(plan.rows.len());
            view.transcript_list.set_follow_mode(FollowMode::Tail);
            view.transcript_list.scroll_to_end();
        } else {
            view.transcript_entering.note_sync(
                &view.transcript_row_keys,
                &plan.keys,
                std::time::Instant::now(),
            );
            match plan_list_sync(
                &view.transcript_row_keys,
                view.transcript_tail_fp,
                &plan.keys,
                plan.tail_fp,
            ) {
                ListSyncPlan::Unchanged => {}
                ListSyncPlan::Reset(count) => {
                    view.transcript_list.reset(count);
                    if view.transcript_list.is_following_tail() {
                        view.transcript_list.scroll_to_end();
                    }
                }
                ListSyncPlan::Splice {
                    start,
                    replace,
                    with,
                } => {
                    view.transcript_list.splice(start..start + replace, with);
                    if view.transcript_list.is_following_tail() {
                        view.transcript_list.scroll_to_end();
                    }
                }
                ListSyncPlan::PrependAndTail {
                    old_prefix,
                    new_prefix,
                    tail_range,
                    remeasure,
                } => {
                    view.transcript_list.splice(0..old_prefix, new_prefix);
                    if let Some((tail_start, tail_replace, tail_with)) = tail_range {
                        view.transcript_list
                            .splice(tail_start..tail_start + tail_replace, tail_with);
                    } else if let Some(range) = remeasure {
                        view.transcript_list.remeasure_items(range);
                    }
                }
                ListSyncPlan::Remeasure(range) => {
                    view.transcript_list.remeasure_items(range);
                    if view.transcript_list.is_following_tail() {
                        view.transcript_list.scroll_to_end();
                    }
                }
            }
        }

        view.transcript_rows = Arc::new(plan.rows);
        view.transcript_row_keys = plan.keys;
        view.transcript_tail_fp = plan.tail_fp;
        view.transcript_cache_key = Some(cache_key);
    }

    let list_state = view.transcript_list.clone();
    let max_y = list_state.max_offset_for_scrollbar().y;
    let cur_y = -list_state.scroll_px_offset_for_scrollbar().y;
    let scrolled_up =
        !list_state.is_following_tail() && max_y > px(40.0) && (max_y - cur_y) > px(48.0);

    // The pill rises out of the chat box when the reader scrolls away, and sinks back.
    let jump_share = reveal_share("chat-jump-latest-share", scrolled_up, window, cx);

    let rows_arc = Arc::clone(&view.transcript_rows);
    let agents_arc = Arc::clone(&view.transcript_agents);
    let md_style = view.markdown_style(&rush);
    let view_entity = cx.entity();

    // A native toolbar is below the Metal view. Keep scrolling text out of its bounds.
    let transcript = v_flex()
        .size_full()
        .when(rush.native_toolbar && !view.is_thread(), |page| {
            page.pt(WINDOW_HEADER_HEIGHT)
        })
        .relative()
        .child(
            div()
                .id("chat-transcript-scroll")
                .when(rush.native_toolbar, |scroll| scroll.overflow_hidden())
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .child(
                    list(list_state.clone(), move |ix, window, cx| {
                        let Some(row) = rows_arc.get(ix) else {
                            return div().into_any_element();
                        };
                        let prev = ix.checked_sub(1).and_then(|i| rows_arc.get(i));
                        let starts_group = starts_message_group(prev, row);
                        let agents_ref = agents_arc.clone();
                        let style = md_style.clone();
                        view_entity.update(cx, |this, cx| {
                            let message = render_transcript_row(
                                row,
                                starts_group,
                                padding,
                                ix,
                                &agents_ref,
                                this,
                                style,
                                rush,
                                window,
                                cx,
                            );
                            // Keep activity outside the message's own entrance and hover toolbar.
                            if this.follow_tail
                                && ix + 1 == rows_arc.len()
                                && let Some(status) = this.render_work_status(cx)
                            {
                                return v_flex()
                                    .w_full()
                                    .child(message)
                                    .child(div().w_full().px(padding).child(status))
                                    .into_any_element();
                            }
                            message
                        })
                    })
                    .size_full()
                    .pb(composer_inset + px(16.0)),
                )
                .when(
                    view.follow_tail && view.transcript_rows.is_empty(),
                    |area| {
                        area.children(view.render_work_status(cx).map(|status| {
                            div()
                                .absolute()
                                .left(padding)
                                .right(padding)
                                .bottom(composer_inset)
                                .child(status)
                        }))
                    },
                )
                // What scrolls under the chat box fades out below it, as under the header.
                .child(crate::theme::fade_below(composer_inset + px(16.0), &rush))
                .vertical_scrollbar(&list_state)
                .when(jump_share > 0.0, |this| {
                    this.child(
                        div()
                            .absolute()
                            .bottom(composer_inset + px(12.0) - POPOVER_TRAVEL * (1.0 - jump_share))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(crate::theme::floating_toolbar(
                                h_flex()
                                    .id("chat-jump-latest")
                                    .h(px(32.0))
                                    .items_center()
                                    .gap(px(6.0))
                                    .pl(px(10.0))
                                    .pr(px(14.0))
                                    .rounded(RADIUS_PILL)
                                    .cursor_pointer()
                                    .smooth()
                                    .hover_bg(rush.fill)
                                    .active_bg(rush.selection)
                                    .child(
                                        Icon::new(IconName::ArrowDown)
                                            .size(crate::theme::ICON_MD)
                                            .text_color(rush.icon),
                                    )
                                    .child(
                                        div()
                                            .type_size(TYPE_SECONDARY)
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rush.text)
                                            .child("Jump to Latest"),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scroll_to_bottom(cx);
                                    })),
                                &rush,
                                jump_share,
                            )),
                    )
                }),
        )
        // The bot pill floats over the transcript (mock `.who`), so messages scroll under it
        // instead of being cut at a fixed header edge. A short `canvas` fade behind it softens
        // what scrolls under (GPUI has no backdrop blur).
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .when(!rush.native_toolbar && !view.is_thread(), |row| {
                    row.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(HEADER_FADE_HEIGHT)
                            .bg({
                                #[allow(clippy::disallowed_methods)]
                                // Floating chat header fade exception.
                                gpui::linear_gradient(
                                    180.0,
                                    gpui::linear_color_stop(rush.canvas.opacity(0.92), 0.0),
                                    gpui::linear_color_stop(rush.canvas.opacity(0.0), 1.0),
                                )
                            }),
                    )
                })
                .child(header),
        )
        .into_any_element();
    (transcript, false)
}

/// Height of the fade behind the floating header: the header row plus a short tail.
const HEADER_FADE_HEIGHT: Pixels = px(68.0);

/// The bot pill toggles the inspector.
#[allow(clippy::too_many_arguments)]
fn render_transcript_header(
    view: &ChatView,
    agent: Option<&crate::models::AgentSummary>,
    bot_id: &str,
    bot_name: &str,
    active_run: Option<&ConversationRun>,
    lead: gpui::Pixels,
    end: gpui::Pixels,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    if view.is_thread() {
        return div().into_any_element();
    }
    let accent = bot_accent(agent, bot_id, rush.is_dark);

    // Window header row: blank area drags the window; the pill sits on the traffic lights'
    // centre line.
    window_drag(h_flex().id("chat-header"))
        .w_full()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(lead)
        .pr(end)
        .items_center()
        .justify_center()
        .child({
            let on_click = cx.listener(|this, _, _, cx| {
                this.toggle_inspector(cx);
            });
            // Before the bot list arrives the pill holds the bot's shape, not a stand-in name.
            let loading = {
                let state = view.app_state().read(cx);
                state.awaiting_first_answer(state.agents_loaded)
            };
            let avatar_el = if loading {
                crate::theme::skeleton_circle(
                    "chat-header-avatar-skeleton",
                    CONTROL_HEIGHT,
                    &rush,
                    cx,
                )
            } else {
                let app = view.app_state().read(cx);
                let presence = if bot_id == "main" {
                    BotPresence::of_main(app, agent)
                } else {
                    agent.map_or(BotPresence::Idle, |a| BotPresence::of_peer(a, false))
                };
                static_presence_avatar(agent, bot_id, f32::from(CONTROL_HEIGHT), presence, cx)
                    .into_any_element()
            };
            let name_el = if loading {
                div()
                    .ml_2()
                    .child(crate::theme::skeleton_text(
                        "chat-header-name-skeleton",
                        px(64.0),
                        crate::theme::TYPE_HEADLINE,
                        &rush,
                        cx,
                    ))
                    .into_any_element()
            } else {
                crate::theme::toolbar_title(div())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .ml_2()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text)
                    .child(bot_name.trim().to_owned())
                    .into_any_element()
            };
            let run_dot = active_run.filter(|r| r.is_active()).map(|run| {
                let waiting = matches!(run.state.as_str(), "awaiting_approval" | "awaiting_input");
                let dot_color = if waiting {
                    rush.attention_fill
                } else {
                    rush.live
                };
                h_flex()
                    .ml_2()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1p5()
                    .child(div().size(px(7.0)).rounded(RADIUS_PILL).bg(dot_color))
                    .when(waiting, |row| {
                        row.child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text_subtle)
                                .child("Waiting on you"),
                        )
                    })
            });
            crate::theme::toolbar_face(
                crate::shell::stops_window_drag(h_flex().id("chat-header-bot")),
                &rush,
            )
            .flex_shrink_1()
            .max_w_full()
            .min_w_0()
            .items_center()
            .pl(crate::theme::toolbar_padding(&rush))
            .pr(px(14.0))
            .cursor_pointer()
            .smooth()
            .hover_bg(if rush.native_toolbar {
                rush.fill
            } else {
                rush.raised
            })
            .hover_border(accent.fill.opacity(0.45))
            .active_bg(rush.selection)
            .on_click(on_click)
            .child(avatar_el)
            .child(name_el)
            .children(run_dot)
        })
        .into_any_element()
}

/// The chat before its history arrives: three messages' shapes (avatar, name, lines) where the
/// first messages will land, in place of an empty state that would say there are none.
fn render_history_skeleton(padding: Pixels, rush: RushTheme, cx: &App) -> AnyElement {
    // Bot, you, bot: lines of different lengths, like a real exchange.
    const MESSAGES: [(f32, &[f32]); 3] = [
        (48.0, &[0.92, 0.64]),
        (32.0, &[0.38]),
        (48.0, &[0.86, 0.94, 0.52]),
    ];
    v_flex()
        .id("chat-history-skeleton")
        .flex_1()
        .min_h_0()
        .w_full()
        .px(padding)
        .pt(px(24.0))
        .gap(px(20.0))
        .children(MESSAGES.iter().enumerate().map(|(n, (name, lines))| {
            h_flex()
                .w_full()
                .items_start()
                .gap(px(MESSAGE_GUTTER_GAP))
                .child(div().pt(px(2.0)).child(crate::theme::skeleton_circle(
                    ("chat-skeleton-avatar", n),
                    px(MESSAGE_AVATAR_SIZE),
                    &rush,
                    cx,
                )))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(crate::theme::skeleton_text(
                            ("chat-skeleton-name", n),
                            px(*name),
                            TYPE_SECONDARY,
                            &rush,
                            cx,
                        ))
                        .children(lines.iter().enumerate().map(|(line, width)| {
                            crate::theme::skeleton_text(
                                SharedString::from(format!("chat-skeleton-line-{n}-{line}")),
                                gpui::relative(*width),
                                crate::theme::TYPE_BODY,
                                &rush,
                                cx,
                            )
                        })),
                )
        }))
        .into_any_element()
}

fn render_empty_state(
    view: &ChatView,
    bot: &BotOption,
    agent: Option<&AgentSummary>,
    padding: Pixels,
    needs_provider: bool,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let (title, hint) = if needs_provider {
        (
            "Connect a model to chat",
            "Sign in with a provider or connect a coding CLI like Claude Code or Codex.",
        )
    } else {
        (
            "What shall we work on?",
            "Ask a question, attach a file, or type @ to browse your Spaces.",
        )
    };
    v_flex()
        .id("chat-empty")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .min_h_full()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .px(padding)
                .gap_4()
                .child(portrait_aura(
                    super::avatar::render_bot_avatar(agent, &bot.id, 104., cx),
                    px(104.),
                    bot_accent(agent, &bot.id, rush.is_dark).fill,
                    &rush,
                ))
                .child(
                    v_flex()
                        .max_w(px(360.))
                        .w_full()
                        .gap_2()
                        .text_center()
                        .child(
                            crate::theme::page_title(div())
                                .text_color(rush.text)
                                .child(title),
                        )
                        .child(
                            div()
                                .prose_size(crate::theme::TYPE_BODY)
                                .text_color(rush.text_muted)
                                .child(hint),
                        ),
                )
                .when(needs_provider, |column| {
                    column.child(super::view::connect_provider_button(
                        view.app_state().clone(),
                    ))
                }),
        )
        .into_any_element()
}
