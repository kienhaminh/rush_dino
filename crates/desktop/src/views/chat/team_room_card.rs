//! A team room in chat shows its progress and members. Expand it to read its tasks and posts.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{AgentSummary, ROOM_AUTHOR, TeamRoom, TeamRoomPost, TeamRoomTask};
use crate::theme::{RADIUS_LG, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, action_icon};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::helpers::TranscriptTurn;
use crate::views::chat::view::ChatView;

/// Longest post body shown in an opened card.
const POST_PREVIEW_CHARS: usize = 600;
const MEMBER_AVATAR: f32 = 20.0;
const LINE_AVATAR: f32 = 16.0;

/// Which turn each room's card follows: the last turn that began before the room opened, or
/// the answer right after it when that turn is the operator's message. Rooms older than the
/// first turn shown wait for earlier history to load.
pub(crate) fn room_slots<'a>(
    turns: &[TranscriptTurn],
    rooms: &'a [TeamRoom],
    has_older: bool,
) -> HashMap<usize, Vec<&'a TeamRoom>> {
    let mut slots: HashMap<usize, Vec<&TeamRoom>> = HashMap::new();
    let Some(last) = turns.len().checked_sub(1) else {
        return slots;
    };
    let times: Vec<Option<DateTime<Utc>>> = turns
        .iter()
        .map(|turn| turn.created_at().and_then(parse_time))
        .collect();
    for room in rooms {
        let ix = match parse_time(&room.created_at) {
            None => last,
            Some(opened) => match times.iter().rposition(|t| t.is_some_and(|t| t <= opened)) {
                Some(ix)
                    if matches!(turns[ix], TranscriptTurn::User(_))
                        && matches!(turns.get(ix + 1), Some(TranscriptTurn::Agent(_))) =>
                {
                    ix + 1
                }
                Some(ix) => ix,
                None if has_older => continue,
                None => 0,
            },
        };
        slots.entry(ix).or_default().push(room);
    }
    slots
}

fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn bot_name(id: &str, agents: &[AgentSummary]) -> String {
    if id == ROOM_AUTHOR {
        "Room".to_owned()
    } else {
        crate::models::agent_display_name(id, agents).to_owned()
    }
}

pub(crate) fn render_team_room_card(
    room: &TeamRoom,
    expanded: bool,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let status_color = if room.is_open() {
        rush.accent_text
    } else {
        rush.text_subtle
    };
    let room_id = room.id.clone();
    let header = h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(TYPE_BODY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(room.title.clone()),
        )
        .when(!room.tasks.is_empty() || !room.posts.is_empty(), |row| {
            let (icon, label) = if expanded {
                (KitIcon::ChevronUp, "Hide room details")
            } else {
                (KitIcon::ChevronDown, "Show room details")
            };
            row.child(
                action_icon(
                    SharedString::from(format!("room-{room_id}-toggle")),
                    icon,
                    label,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_room(&room_id, cx))),
            )
        });

    let mut members = h_flex().flex_wrap().items_center().gap_1();
    for id in room.member_ids() {
        let agent = agents.iter().find(|a| a.id == id);
        let label = if id == room.lead {
            format!("{} · lead", bot_name(&id, agents))
        } else {
            bot_name(&id, agents)
        };
        let label = SharedString::from(label);
        let target = id.clone();
        members = members.child(
            div()
                .id(SharedString::from(format!("room-{}-member-{id}", room.id)))
                .flex()
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_bot(target.clone(), cx);
                }))
                .child(render_bot_avatar(agent, &id, MEMBER_AVATAR, cx)),
        );
    }

    let blocked = room
        .tasks
        .iter()
        .filter(|task| task.status == "blocked")
        .count();
    let mut card = v_flex()
        .w_full()
        .gap_1()
        .px_4()
        .py_3()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .child(header)
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(TYPE_MICRO)
                .child(members)
                .child(div().text_color(status_color).child(room.status_label()))
                .when(blocked > 0, |row| {
                    row.child(
                        div()
                            .text_color(rush.danger)
                            .child(format!("{blocked} blocked")),
                    )
                }),
        );

    if expanded && !room.tasks.is_empty() {
        let mut tasks = v_flex().w_full().pt_1().gap_1();
        for task in &room.tasks {
            tasks = tasks.child(render_task_line(task, agents, rush, cx));
        }
        card = card.child(tasks);
    }

    if expanded && !room.posts.is_empty() {
        let mut posts = v_flex().w_full().gap_3().pt_1();
        for post in &room.posts {
            posts = posts.child(render_post(post, agents, rush, cx));
        }
        card = card.child(posts);
    }
    card.into_any_element()
}

fn render_task_line(
    task: &TeamRoomTask,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let assignee = task.assigned_agent.clone().unwrap_or_default();
    let mut status = task.status_label().to_owned();
    if let Some(reviewer) = task.reviewer.as_deref() {
        match task.review_state.as_str() {
            "pending" => status = format!("Reviewed by {}", bot_name(reviewer, agents)),
            "passed" => status = format!("Done · checked by {}", bot_name(reviewer, agents)),
            _ => {}
        }
    }
    let status_color = match task.status.as_str() {
        "blocked" => rush.danger,
        "done" => rush.text_subtle,
        _ => rush.text_muted,
    };
    h_flex()
        .w_full()
        .items_center()
        .gap_2()
        .text_size(TYPE_SECONDARY)
        .child(render_bot_avatar(
            agents.iter().find(|a| a.id == assignee),
            &assignee,
            LINE_AVATAR,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rush.text)
                .child(task.title.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_size(TYPE_MICRO)
                .text_color(status_color)
                .child(status),
        )
        .into_any_element()
}

fn render_post(
    post: &TeamRoomPost,
    agents: &[AgentSummary],
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let mut body = post.body.trim().to_owned();
    if body.chars().count() > POST_PREVIEW_CHARS {
        body = body.chars().take(POST_PREVIEW_CHARS).collect();
        body.push('…');
    }
    let by_room = post.author == ROOM_AUTHOR;
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .when(!by_room, |row| {
                    row.child(render_bot_avatar(
                        agents.iter().find(|a| a.id == post.author),
                        &post.author,
                        LINE_AVATAR,
                        cx,
                    ))
                })
                .child(format!(
                    "{} · {}",
                    bot_name(&post.author, agents),
                    post.kind_label()
                )),
        )
        .child(
            div()
                .w_full()
                .text_size(TYPE_SECONDARY)
                .line_height(relative(1.45))
                .text_color(if by_room {
                    rush.text_subtle
                } else {
                    rush.text_muted
                })
                .when(!by_room, |d| d.pl(px(LINE_AVATAR + 4.0)))
                .child(body),
        )
        .into_any_element()
}
