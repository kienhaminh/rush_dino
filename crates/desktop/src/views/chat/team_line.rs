//! A team line: the messages bots sent each other between two messages of a chat, read as
//! one quiet summary (who, how many) that opens to each message on demand. When the stretch
//! led to the chat bot's reply, the line sits in that reply's header instead of a row of its
//! own.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::{AgentSummary, TeamMessage};
use crate::theme::TypeScale as _;
use crate::theme::{
    ICON_SM, RADIUS_SM, RushTheme, SmoothHoverExt as _, TYPE_MICRO, disclosure_icon,
};
use crate::views::chat::avatar::{STACK_OVERLAP_SHARE, render_stacked_bot_avatar};
use crate::views::chat::message_row::message_clock_time;
use crate::views::chat::turn_cards::note_bot_identity;
use crate::views::chat::view::ChatView;

/// Bots a summary shows by face and name; the rest read as `+N`.
const SHOWN_BOTS: usize = 3;
/// Avatar size in a team line: the summary's stack and each opened message.
const LINE_AVATAR: f32 = 16.0;
/// Longest preview kept per message; the row truncates it to one line anyway.
const PREVIEW_CHARS: usize = 240;

/// One message a bot sent another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeamExchange {
    /// Stable id: the team message's own, or the wake turn's id and its sender.
    pub id: String,
    pub from: String,
    pub to: String,
    /// The message on one line, when the chat has it.
    pub text: Option<String>,
    pub at: Option<String>,
}

impl TeamExchange {
    pub(crate) fn from_team_message(item: &TeamMessage) -> Self {
        Self {
            id: item.id.clone(),
            from: item.from_agent.clone(),
            to: item.to_agent.clone(),
            text: one_line(&item.content),
            at: Some(item.created_at.clone()).filter(|at| !at.is_empty()),
        }
    }
}

/// The messages bots sent each other between two messages of a chat, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TeamActivity {
    pub exchanges: Vec<TeamExchange>,
    /// The bots the summary names, in the order they first took part. The chat's own bot is
    /// left out: the chat is already theirs.
    pub bots: Vec<String>,
    /// The bot whose chat this is: a click on a message opens the bot on its other side.
    pub chat_bot: String,
}

impl TeamActivity {
    /// The id its open state is kept under: its first message's, so the line keeps its state
    /// when more messages join it or it moves into the reply it led to.
    pub(crate) fn key(&self) -> &str {
        self.exchanges.first().map_or("", |e| e.id.as_str())
    }

    /// Appends a later stretch, naming its new bots after the ones already named.
    pub(crate) fn absorb(&mut self, later: TeamActivity) {
        self.exchanges.extend(later.exchanges);
        for bot in later.bots {
            if !self.bots.contains(&bot) {
                self.bots.push(bot);
            }
        }
    }

    /// "Ethan", "Ethan and Owen", "Owen, Ethan and Nora", "Owen, Ethan +2".
    pub(crate) fn names(&self, agents: &[AgentSummary]) -> String {
        let name = |id: &String| note_bot_identity(id, agents).1;
        match self.bots.as_slice() {
            [] => String::new(),
            [one] => name(one),
            [a, b] => format!("{} and {}", name(a), name(b)),
            [a, b, c] => format!("{}, {} and {}", name(a), name(b), name(c)),
            [a, b, rest @ ..] => format!("{}, {} +{}", name(a), name(b), rest.len()),
        }
    }

    /// "1 message", "3 messages".
    pub(crate) fn count_label(&self) -> String {
        match self.exchanges.len() {
            1 => "1 message".to_owned(),
            n => format!("{n} messages"),
        }
    }
}

/// A message's text on one line: whitespace folded, cut at [`PREVIEW_CHARS`].
pub(crate) fn one_line(text: &str) -> Option<String> {
    let plain = crate::models::spaces::tags_as_text(text);
    let folded = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if folded.is_empty() {
        return None;
    }
    Some(match folded.char_indices().nth(PREVIEW_CHARS) {
        Some((cut, _)) => format!("{}…", folded[..cut].trim_end()),
        None => folded,
    })
}

/// The summary: who took part and how many messages, with a chevron that opens each one.
pub(crate) fn render_team_summary(
    element_id: SharedString,
    activity: &TeamActivity,
    open: bool,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let key = activity.key().to_owned();
    let mut faces = h_flex().items_center().flex_shrink_0();
    for (ix, id) in activity.bots.iter().take(SHOWN_BOTS).enumerate() {
        let (agent, _) = note_bot_identity(id, agents);
        faces = faces.child(
            div()
                .when(ix > 0, |this| {
                    this.ml(px(-LINE_AVATAR * STACK_OVERLAP_SHARE))
                })
                .flex()
                .child(render_stacked_bot_avatar(
                    agent,
                    id,
                    LINE_AVATAR,
                    rush.canvas,
                    cx,
                )),
        );
    }
    let label = format!("{} ({})", activity.names(agents), activity.count_label());
    h_flex()
        .id(element_id)
        .min_w_0()
        .h(px(20.0))
        .gap_1p5()
        .items_center()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .cursor_pointer()
        .child(faces)
        .child(div().min_w_0().truncate().child(label))
        .child(
            Icon::new(disclosure_icon(open))
                .size(ICON_SM)
                .flex_shrink_0()
                .text_color(rush.icon),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_team_line(key.clone(), cx);
        }))
        .smooth()
        .hover_text(rush.text)
        .into_any_element()
}

/// Each message of an opened line: when, who to whom, and its first line. A click opens the
/// chat of the bot on the other side.
pub(crate) fn render_team_exchanges(
    activity: &TeamActivity,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let chat_bot = activity.chat_bot.as_str();
    let is_chat_bot = |id: &str| {
        id == chat_bot
            || agents
                .iter()
                .any(|a| a.matches_id(chat_bot) && a.matches_id(id))
    };
    let party = |id: &str| {
        let (agent, name) = note_bot_identity(id, agents);
        h_flex()
            .flex_shrink_0()
            .gap_1()
            .items_center()
            .child(crate::views::chat::avatar::render_bot_avatar(
                agent,
                id,
                LINE_AVATAR,
                cx,
            ))
            .child(
                div()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .child(name),
            )
    };
    let rows = activity.exchanges.iter().map(|exchange| {
        let other = if is_chat_bot(&exchange.from) {
            exchange.to.clone()
        } else {
            exchange.from.clone()
        };
        h_flex()
            .id(SharedString::from(format!("team-exchange-{}", exchange.id)))
            .w_full()
            .min_w_0()
            .h(px(24.0))
            .px(px(6.0))
            .gap(px(6.0))
            .items_center()
            .rounded(RADIUS_SM)
            .type_size(TYPE_MICRO)
            .cursor_pointer()
            .when_some(message_clock_time(exchange.at.as_deref()), |row, time| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .font_family(MONO_FONT_FAMILY)
                        .text_color(rush.text_subtle)
                        .child(time),
                )
            })
            .child(party(&exchange.from))
            .child(
                Icon::new(KitIcon::ArrowRight)
                    .size(ICON_SM)
                    .flex_shrink_0()
                    .text_color(rush.text_subtle),
            )
            .child(party(&exchange.to))
            .when_some(exchange.text.clone(), |row, text| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rush.text_subtle)
                        .child(text),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_bot(other.clone(), cx);
            }))
            .smooth()
            .hover_bg(rush.fill)
            .active_bg(rush.selection)
            .into_any_element()
    });
    v_flex()
        .w_full()
        .min_w_0()
        .ml(px(-6.0))
        .children(rows)
        .into_any_element()
}

/// A stretch no reply followed (yet): the summary on a line of its own, centred like a note,
/// with its messages under it once opened.
pub(crate) fn render_team_note(
    activity: &TeamActivity,
    open: bool,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let summary = render_team_summary(
        SharedString::from(format!("team-note-{}", activity.key())),
        activity,
        open,
        agents,
        rush,
        cx,
    );
    v_flex()
        .w_full()
        .items_center()
        .gap_1()
        .child(summary)
        .when(open, |col| {
            col.child(
                div()
                    .w_full()
                    .max_w(px(640.0))
                    .child(render_team_exchanges(activity, agents, rush, cx)),
            )
        })
        .into_any_element()
}
