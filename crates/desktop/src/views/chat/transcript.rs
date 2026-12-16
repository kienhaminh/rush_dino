use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use chrono::Local;
use gpui::{
    AnyElement, Context, FollowMode, InteractiveElement as _, IntoElement, ParentElement as _,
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
use crate::shell::window_drag;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, RADIUS_PILL, RushTheme, SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY,
    ghost_button, hover_scope,
};
use crate::views::chat::avatar::bot_accent;
use crate::views::chat::helpers::{
    BotOption, TranscriptTurn, active_bot_option, build_bot_options, format_day_label_with_today,
    group_agent_notes_by_turn_index, group_messages_into_turns, is_human_or_main, paginate_turns,
    shows_in_peer_chat,
};
use crate::views::chat::input_requests::render_pending_input_request;
use crate::views::chat::message_row::{
    MessageAuthor, SlackMessageRow, bot_message_avatar, copy_action_button, message_clock_time,
    operator_avatar, should_group_consecutive,
};
use crate::views::chat::motion::{EnterMotion, animate_enter};
use crate::views::chat::presence::{BotPresence, static_presence_avatar};
use crate::views::chat::turn_cards::{
    parse_operator_message, render_agent_message_note, render_agent_turn,
    render_direct_operator_message, render_failed_run_notice, render_live_stream_bubble,
    render_peer_bot_reply, render_working_bubble, trace_button, trace_button_id,
};
use crate::views::chat::view::ChatView;

/// Column gap between compact grouped transcript rows.
const SAME_SENDER_GAP: Pixels = px(2.0);
/// Extra top space on a non-compact row (sender change or >5m gap), reaching `8px` total.
const SENDER_CHANGE_EXTRA: Pixels = px(6.0);
/// Extra top space before a note (`Messaged …`, `Message from …`), so it sits `12px` from the
/// bubble above.
const NOTE_EXTRA: Pixels = px(8.0);
/// Extra top space on the row after a note, so the bubble it introduces sits `8px` below it.
const AFTER_NOTE_EXTRA: Pixels = px(4.0);

#[derive(Clone)]
pub(crate) struct RenderedReply {
    pub element_id: SharedString,
    pub copy_prefix: SharedString,
    pub markdown: SharedString,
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
        extra_top: Pixels,
    },
    /// Bots Dino messaged (`Messaged`), or whose message started its turn (`Message from`).
    AgentNote {
        id: String,
        target_agent_ids: Vec<String>,
        prefix: &'static str,
        extra_top: Pixels,
    },
    PeerHandoffNote {
        id: String,
        target_id: String,
        prefix: &'static str,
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
        content_len: usize,
        created_at: Option<String>,
        compact: bool,
        ui_widgets: Vec<UiWidgetData>,
        extra_top: Pixels,
    },
    PeerWorking {
        extra_top: Pixels,
    },
    ActiveRun {
        run: ConversationRun,
        live_text: Option<SharedString>,
        live_len: usize,
        trace_id: Option<String>,
        extra_top: Pixels,
    },
    FailedRun {
        error: Option<String>,
        extra_top: Pixels,
    },
    PendingInputRequest {
        request: InputRequest,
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
            | Self::AgentNote { extra_top, .. }
            | Self::PeerHandoffNote { extra_top, .. }
            | Self::PeerOperatorMessage { extra_top, .. }
            | Self::PeerBotReply { extra_top, .. }
            | Self::PeerWorking { extra_top }
            | Self::ActiveRun { extra_top, .. }
            | Self::FailedRun { extra_top, .. }
            | Self::PendingInputRequest { extra_top, .. } => *extra_top,
        }
    }

    fn extra_top_mut(&mut self) -> Option<&mut Pixels> {
        match self {
            Self::LoadOlder { .. } | Self::DayDivider(_) => None,
            Self::MainUserTurn { extra_top, .. }
            | Self::MainAgentTurn { extra_top, .. }
            | Self::AgentNote { extra_top, .. }
            | Self::PeerHandoffNote { extra_top, .. }
            | Self::PeerOperatorMessage { extra_top, .. }
            | Self::PeerBotReply { extra_top, .. }
            | Self::PeerWorking { extra_top }
            | Self::ActiveRun { extra_top, .. }
            | Self::FailedRun { extra_top, .. }
            | Self::PendingInputRequest { extra_top, .. } => Some(extra_top),
        }
    }

    fn is_note(&self) -> bool {
        matches!(self, Self::AgentNote { .. } | Self::PeerHandoffNote { .. })
    }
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
) -> TranscriptPlan {
    let mut rows = Vec::new();
    let mut keys = Vec::new();
    let is_live = active_bot.is_main && active_run.is_some_and(ConversationRun::is_active);
    let has_pending_requests = !pending_requests.is_empty();
    let today = Local::now().date_naive();
    let main_id = agents.iter().find(|a| a.is_main()).map(|a| a.id.as_str());

    if active_bot.is_main {
        let turns = group_messages_into_turns(combined_messages);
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
                        keys.push(format!("from:{}", msg.id));
                        rows.push(TranscriptRow::AgentNote {
                            id: msg.id.clone(),
                            target_agent_ids: senders,
                            prefix: "Message from",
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
                            extra_top,
                        });
                        prev_sender = Some("agent");
                        prev_created_at = curr_created_at;
                    }
                }
            }
            if let Some(groups) = agent_notes.get(&ix) {
                for group in groups {
                    keys.push(format!("note:{}", group.id));
                    rows.push(TranscriptRow::AgentNote {
                        id: group.id.clone(),
                        target_agent_ids: group.target_agent_ids.clone(),
                        prefix: "Messaged",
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
        for item in direct_messages
            .iter()
            .filter(|item| shows_in_peer_chat(item))
        {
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
            let is_operator_side = to_this_bot && is_human_or_main(&item.from_agent, main_id);
            let is_direct_reply = from_this_bot && is_human_or_main(&item.to_agent, main_id);
            if !is_operator_side && !is_direct_reply {
                let target_id = if from_this_bot {
                    item.to_agent.clone()
                } else {
                    item.from_agent.clone()
                };
                let prefix = if from_this_bot {
                    "Messaged"
                } else {
                    "Message from"
                };
                keys.push(format!("peer-note:{}", item.id));
                rows.push(TranscriptRow::PeerHandoffNote {
                    id: item.id.clone(),
                    target_id,
                    prefix,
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
                    content: SharedString::from(peer_markdown),
                    created_at: Some(item.created_at.clone()),
                    compact,
                    ui_widgets,
                    extra_top,
                });
                prev_side = Some("bot");
                prev_created_at = Some(item.created_at.as_str());
            }
        }
        if bot_is_working && !has_pending_requests {
            keys.push("peer-working".to_owned());
            rows.push(TranscriptRow::PeerWorking {
                extra_top: SENDER_CHANGE_EXTRA,
            });
        }
    }

    // A reply shows once, complete: the text being written is never streamed into the chat.
    if let Some(run) = active_run.filter(|run| {
        should_show_active_run_bubble(active_bot.is_main, active_run, has_pending_requests)
            && !run_just_spoke(run, combined_messages)
    }) {
        keys.push(format!("active-run:{}", run.id));
        rows.push(TranscriptRow::ActiveRun {
            run: run.clone(),
            live_text: None,
            live_len: 0,
            trace_id: run.trace_id.clone().filter(|_| developer_mode),
            extra_top: SENDER_CHANGE_EXTRA,
        });
    } else if active_bot.is_main
        && !has_pending_requests
        && active_run.is_none()
        && let Some(draft) = live_draft.filter(|d| !d.text.is_empty() || !d.thinking.is_empty())
    {
        keys.push(format!("active-run:{}", draft.run_id));
        rows.push(TranscriptRow::ActiveRun {
            run: ConversationRun {
                id: draft.run_id.clone(),
                state: "running".to_owned(),
                error: None,
                title: None,
                active_tool: None,
                provider: None,
                model: None,
                conversation_id: None,
                abort_requested: None,
                trace_id: None,
                plan: Vec::new(),
            },
            live_text: None,
            live_len: 0,
            trace_id: None,
            extra_top: SENDER_CHANGE_EXTRA,
        });
    }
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
            request: req.clone(),
            primary: ix == 0,
            extra_top: SENDER_CHANGE_EXTRA,
        });
    }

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

fn hash_row_tail(row: &TranscriptRow, hasher: &mut DefaultHasher) {
    match row {
        TranscriptRow::MainAgentTurn {
            turn_id,
            combined_text_len,
            replies,
            compact,
            live,
            show_retry,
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
        TranscriptRow::ActiveRun {
            run,
            live_len,
            trace_id,
            ..
        } => {
            run.id.hash(hasher);
            run.state.hash(hasher);
            run.active_tool.hash(hasher);
            run.current_step().hash(hasher);
            run.title.hash(hasher);
            live_len.hash(hasher);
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
            ..
        } => {
            id.hash(hasher);
            content_len.hash(hasher);
            compact.hash(hasher);
            ui_widgets.len().hash(hasher);
        }
        TranscriptRow::PendingInputRequest {
            request, primary, ..
        } => {
            request.request_id.hash(hasher);
            primary.hash(hasher);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn render_transcript_row(
    row: &TranscriptRow,
    padding: Pixels,
    ix: usize,
    total_rows: usize,
    agents: &[AgentSummary],
    view: &ChatView,
    md_style: TextViewStyle,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let inner = match row {
        TranscriptRow::LoadOlder { hidden_turns } => {
            let label = if *hidden_turns > 0 {
                format!("Show earlier turns ({hidden_turns})")
            } else {
                "Show earlier turns".to_owned()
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
                render_direct_operator_message(content.clone(), false, rush),
                rush,
            )
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .actions(actions)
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
            if !copy_text.is_empty() {
                actions.push(copy_action_button(
                    SharedString::from(format!("copy-main-agent-{turn_id}")),
                    copy_text,
                ));
            }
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
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .actions(actions)
            .into_any_element()
        }
        TranscriptRow::AgentNote {
            id,
            target_agent_ids,
            prefix,
            ..
        } => render_agent_message_note(id, target_agent_ids, agents, prefix, rush, cx),
        TranscriptRow::PeerHandoffNote {
            id,
            target_id,
            prefix,
            ..
        } => render_agent_message_note(
            id,
            std::slice::from_ref(target_id),
            agents,
            prefix,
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
                render_direct_operator_message(content.clone(), false, rush),
                rush,
            )
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .actions(actions)
            .into_any_element()
        }
        TranscriptRow::PeerBotReply {
            id,
            element_id,
            copy_prefix,
            content,
            created_at,
            compact,
            ui_widgets,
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
            if !content.trim().is_empty() {
                actions.push(copy_action_button(
                    SharedString::from(format!("copy-peer-bot-{id}")),
                    content.to_string(),
                ));
            }
            let body = render_peer_bot_reply(
                element_id.clone(),
                copy_prefix.clone(),
                content.clone(),
                ui_widgets,
                &view.widget_code_views,
                rush,
                md_style,
                cx,
            );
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
            .compact(*compact)
            .timestamp(message_clock_time(created_at.as_deref()).map(SharedString::from))
            .actions(actions)
            .into_any_element()
        }
        TranscriptRow::PeerWorking { .. } => {
            let bot_id = view
                .app_state()
                .read(cx)
                .active_bot_id
                .clone()
                .unwrap_or_default();
            let agent = agents.iter().find(|a| a.matches_id(&bot_id));
            render_working_bubble(agent, &bot_id, cx)
        }
        TranscriptRow::ActiveRun {
            run,
            live_text,
            trace_id,
            ..
        } => {
            let agent = agents.iter().find(|a| a.is_main());
            let bubble = render_live_stream_bubble(
                run,
                live_text.as_ref(),
                agent,
                "main",
                md_style,
                rush,
                cx,
            );
            match trace_id {
                Some(trace) => v_flex()
                    .w_full()
                    .items_start()
                    .gap_1()
                    .child(bubble)
                    .child(trace_button("active-run", trace.clone(), cx))
                    .into_any_element(),
                None => bubble,
            }
        }
        TranscriptRow::FailedRun { error, .. } => render_failed_run_notice(error.as_deref(), rush),
        TranscriptRow::PendingInputRequest {
            request, primary, ..
        } => render_pending_input_request(view, request, *primary, rush, cx),
    };

    let top_pad = if ix == 0 {
        px(HEADER_ROW_HEIGHT + HEADER_PILL_TOP) + padding
    } else {
        SAME_SENDER_GAP + row.extra_top()
    };
    let bottom_pad = if ix + 1 == total_rows {
        px(16.0)
    } else {
        px(0.0)
    };

    let key = view.transcript_row_keys.get(ix).map(String::as_str);
    let inner = match (key, EnterMotion::for_row(row)) {
        (Some(key), Some(motion))
            if view
                .transcript_entering
                .is_entering(key, std::time::Instant::now()) =>
        {
            animate_enter(inner, key, motion)
        }
        _ => inner,
    };

    v_flex()
        .w_full()
        .px(padding)
        .pt(top_pad)
        .pb(bottom_pad)
        .child(v_flex().w_full().min_w_0().child(inner))
        .into_any_element()
}

/// Whether the newest message in the chat is this run's own: then its status row stays hidden
/// under it until the bot starts its next tool.
pub(crate) fn run_just_spoke(run: &ConversationRun, messages: &[ChatMessage]) -> bool {
    let has_tool = run
        .active_tool
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty());
    let Some(run_trace) = run.trace_id.as_deref().filter(|_| !has_tool) else {
        return false;
    };
    messages
        .iter()
        .rev()
        .find(|m| {
            m.role != ChatRole::Tool && !(m.role == ChatRole::Assistant && m.tool_calls.is_some())
        })
        .is_some_and(|m| {
            m.role == ChatRole::Assistant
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
    h_flex()
        .w_full()
        .justify_center()
        .pt_3()
        .pb_1()
        .child(
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(label),
        )
        .into_any_element()
}

/// Returns the transcript and whether it already contains the provider action.
pub fn render_transcript_area(
    view: &mut ChatView,
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> (AnyElement, bool) {
    let rush = *cx.rush_theme();
    let padding = crate::theme::page_content_padding(window);
    let composer_inset = view.composer_height + padding;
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
            && (active_agent.as_ref().is_some_and(|a| {
                matches!(
                    a.mood,
                    AgentMood::Focused
                        | AgentMood::Researching
                        | AgentMood::Collaborating
                        | AgentMood::WaitingApproval
                )
            }) || app_state.direct_bot_messages.iter().any(|m| {
                m.to_agent == active_bot.id && matches!(m.state.as_str(), "pending" | "processing")
            }));
        let is_empty = if active_bot.is_main {
            app_state.messages.is_empty()
                && pending_requests.is_empty()
                && !is_live
                && !has_live_draft
        } else {
            !app_state.direct_bot_messages.iter().any(shows_in_peer_chat)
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

    let header_lead = crate::shell::row_start(px(16.0), view.app_state().read(cx), window);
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
        rush,
        cx,
    );

    if is_empty {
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
                .flex_1()
                .min_h_0()
                .w_full()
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

    for req in &pending_requests {
        view.ensure_request_draft(req, window, cx);
    }

    if view.transcript_cache_key.as_ref() != Some(&cache_key) {
        let sync_key = format!("{}:{}", cache_key.conversation_id, active_bot.id);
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
            )
        };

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

    let total_rows = view.transcript_rows.len();
    let list_state = view.transcript_list.clone();
    let max_y = list_state.max_offset_for_scrollbar().y;
    let cur_y = -list_state.scroll_px_offset_for_scrollbar().y;
    let scrolled_up =
        !list_state.is_following_tail() && max_y > px(40.0) && (max_y - cur_y) > px(48.0);

    let rows_arc = Arc::clone(&view.transcript_rows);
    let agents_arc = Arc::clone(&view.transcript_agents);
    let md_style = view.markdown_style(&rush);
    let view_entity = cx.entity();

    let transcript = v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .relative()
        .child(
            div()
                .id("chat-transcript-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .child(
                    list(list_state.clone(), move |ix, _window, cx| {
                        let Some(row) = rows_arc.get(ix) else {
                            return div().into_any_element();
                        };
                        let agents_ref = agents_arc.clone();
                        let style = md_style.clone();
                        view_entity.update(cx, |this, cx| {
                            render_transcript_row(
                                row,
                                padding,
                                ix,
                                total_rows,
                                &agents_ref,
                                this,
                                style,
                                rush,
                                cx,
                            )
                        })
                    })
                    .size_full()
                    .pb(composer_inset),
                )
                .vertical_scrollbar(&list_state)
                .when(scrolled_up, |this| {
                    this.child(
                        div()
                            .absolute()
                            .bottom(composer_inset + px(12.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                // Same frosted pill as the bot header pill, so the two
                                // floating controls over the transcript read as one family.
                                h_flex()
                                    .id("chat-jump-latest")
                                    .h(px(32.0))
                                    .items_center()
                                    .gap(px(6.0))
                                    .pl(px(10.0))
                                    .pr(px(14.0))
                                    .rounded(RADIUS_PILL)
                                    .bg(rush.surface.opacity(0.86))
                                    .border_1()
                                    .border_color(rush.hair)
                                    .shadow(rush.shadow_control())
                                    .cursor_pointer()
                                    .smooth()
                                    .hover_bg(rush.surface)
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
                                            .child("Jump to latest"),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scroll_to_bottom(cx);
                                    })),
                            ),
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
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(HEADER_FADE_HEIGHT))
                        // Keeps the work area's rounded top-left corner.
                        .rounded_tl(crate::theme::RADIUS_WORK)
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
                .child(header),
        )
        .into_any_element();
    (transcript, false)
}

/// Height of the fade behind the floating header: the header row plus a short tail.
const HEADER_FADE_HEIGHT: f32 = 76.0;
/// Inner height of the floating header row housing the 44px avatar bot pill.
const HEADER_ROW_HEIGHT: f32 = 50.0;
/// Room above the bot pill so it does not sit against the window's top edge.
pub(super) const HEADER_PILL_TOP: f32 = 10.0;

/// The bot pill toggles the inspector.
#[allow(clippy::too_many_arguments)]
fn render_transcript_header(
    view: &ChatView,
    agent: Option<&crate::models::AgentSummary>,
    bot_id: &str,
    bot_name: &str,
    active_run: Option<&ConversationRun>,
    lead: gpui::Pixels,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let accent = bot_accent(agent, bot_id, rush.is_dark);

    // Window header row: blank area drags the window; the pill sits on the traffic lights'
    // centre line.
    window_drag(h_flex().id("chat-header"))
        .w_full()
        .h(px(HEADER_ROW_HEIGHT + HEADER_PILL_TOP))
        .flex_shrink_0()
        .pt(px(HEADER_PILL_TOP))
        .pl(lead)
        .pr_4()
        .items_center()
        .justify_center()
        .child({
            let on_click = cx.listener(|this, _, _, cx| {
                this.toggle_inspector(cx);
            });
            let avatar_el = {
                let app = view.app_state().read(cx);
                let presence = if bot_id == "main" {
                    BotPresence::of_main(app, agent)
                } else {
                    agent.map_or(BotPresence::Idle, |a| BotPresence::of_peer(a, false))
                };
                static_presence_avatar(agent, bot_id, 36.0, presence, cx)
            };
            let name_el = crate::theme::toolbar_title(div())
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .ml_2()
                .min_w_0()
                .truncate()
                .text_color(rush.text)
                .child(bot_name.to_owned());
            let run_dot = active_run.filter(|r| r.is_active()).map(|run| {
                let waiting = matches!(run.state.as_str(), "awaiting_approval" | "awaiting_input");
                let dot_color = if waiting {
                    rush.attention_fill
                } else {
                    rush.accent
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
            hover_scope("chat-header-bot-scope", move |progress, _, _| {
                div()
                    .id("chat-header-bot-scope")
                    .max_w_full()
                    .min_w_0()
                    .child(
                        crate::shell::stops_window_drag(h_flex().id("chat-header-bot"))
                            .h(px(44.0))
                            .max_w_full()
                            .min_w_0()
                            .items_center()
                            .pl(px(5.0))
                            .pr(px(14.0 - 6.0 * progress))
                            .rounded(RADIUS_PILL)
                            // Solid opaque `surface` pill with an accent border ring so scrolled text stays cleanly hidden.
                            .bg(rush.surface)
                            .border_1()
                            // The ring carries the bot's color, like its avatar and the send button.
                            .border_color(accent.fill.opacity(0.75))
                            .shadow(rush.shadow_control())
                            .cursor_pointer()
                            .smooth()
                            .hover_bg(rush.surface)
                            .hover_border(accent.fill)
                            .active_bg(rush.selection)
                            .on_click(on_click)
                            .child(avatar_el)
                            .child(name_el)
                            .children(run_dot)
                            .child(
                                div()
                                    .w(px(16.0 * progress))
                                    .ml(px(4.0 * progress))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .opacity(progress)
                                    .when(progress <= 0.01, |s| s.invisible())
                                    .child(
                                        Icon::new(IconName::ChevronRight)
                                            .size(crate::theme::ICON_LG)
                                            .text_color(rush.text_muted),
                                    ),
                            ),
                    )
            })
        })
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
                .child(super::avatar::render_bot_avatar(agent, &bot.id, 104., cx))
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
