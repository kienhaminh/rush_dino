use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex,
};

use crate::models::{AgentMood, AgentSummary, ConversationRun, TeamMessage};
use crate::theme::{
    ActiveRushTheme as _, COLUMN_MAX_WIDTH, RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_BODY,
    TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::helpers::{
    BotOption, TranscriptTurn, active_bot_option, build_bot_options, format_day_label,
    group_agent_notes_by_turn_index, group_messages_into_turns, is_human_or_main, paginate_turns,
};
use crate::views::chat::input_requests::render_pending_input_requests;
use crate::views::chat::turn_cards::{
    render_active_run_bubble, render_agent_message_note, render_agent_turn,
    render_direct_bot_reply, render_direct_operator_message, render_failed_run_notice,
    render_user_turn, render_working_bubble,
};
use crate::views::chat::view::ChatView;

const STARTER_PROMPTS: [&str; 4] = [
    "What can you help me with in this workspace?",
    "Summarize my active agents and recent activity",
    "Draft a step-by-step plan for a task",
    "Inspect the latest conversation and suggest next steps",
];

fn render_day_divider(label: String, rush: RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .justify_center()
        .py_1()
        .child(
            div()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child(label),
        )
        .into_any_element()
}

fn render_peer_bot_elements(
    bot: &BotOption,
    messages: &[TeamMessage],
    agents: &[AgentSummary],
    bot_is_working: bool,
    has_pending_requests: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> Vec<AnyElement> {
    let mut elements = Vec::new();
    let mut prev_day: Option<String> = None;
    let mut prev_side: Option<&'static str> = None;

    for item in messages {
        let day = format_day_label(Some(item.created_at.as_str()));
        let show_day = day.is_some() && day != prev_day;
        if let Some(label) = day {
            if show_day {
                elements.push(render_day_divider(label.clone(), rush));
            }
            prev_day = Some(label);
        }

        let from_this_bot = item.from_agent == bot.id;
        let to_this_bot = item.to_agent == bot.id;
        let is_operator_side = to_this_bot && is_human_or_main(&item.from_agent);
        let is_direct_reply = from_this_bot && is_human_or_main(&item.to_agent);

        if !is_operator_side && !is_direct_reply {
            let target = if from_this_bot {
                item.to_agent.clone()
            } else {
                item.from_agent.clone()
            };
            let prefix = if from_this_bot {
                "Messaged"
            } else {
                "Message from"
            };
            elements.push(render_agent_message_note(
                &item.id,
                &[target],
                agents,
                prefix,
                rush,
                cx,
            ));
            prev_side = Some("handoff");
        } else if is_operator_side {
            let status_footer = if item.state == "pending" || item.state == "processing" {
                let via = if item.from_agent == "main" {
                    "Via Dino · "
                } else {
                    ""
                };
                let status = if item.state == "pending" {
                    "Queued"
                } else {
                    "Working"
                };
                Some(format!("{via}{status}"))
            } else {
                None
            };
            let consecutive = !show_day && prev_side == Some("operator");
            elements.push(render_direct_operator_message(
                &item.content,
                status_footer,
                !consecutive && prev_side.is_some(),
                rush,
            ));
            prev_side = Some("operator");
        } else {
            elements.push(render_direct_bot_reply(&item.id, &item.content, rush));
            prev_side = Some("bot");
        }
    }

    if bot_is_working && !has_pending_requests {
        elements.push(render_working_bubble(
            &format!("{} is working…", bot.name),
            rush,
        ));
    }

    elements
}

pub fn render_transcript_area(
    view: &mut ChatView,
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);

    let agents = app_state.agents.clone();
    let team_activity = app_state.team_activity.clone();
    let direct_messages = app_state.direct_bot_messages.clone();
    let bot_options = build_bot_options(&agents);
    let active_bot = active_bot_option(&bot_options, app_state.active_bot_id.as_deref()).clone();
    let active_agent = agents.iter().find(|a| a.id == active_bot.id).cloned();
    let active_run = app_state
        .conversation_state
        .as_ref()
        .and_then(|s| s.active_run.clone());
    let pending_requests = app_state
        .conversation_state
        .as_ref()
        .map(|s| s.pending_input_requests.clone())
        .unwrap_or_default();

    let mut combined_messages = view.older_messages().to_vec();
    for msg in &app_state.messages {
        if !combined_messages
            .iter()
            .any(|m| !m.id.is_empty() && m.id == msg.id)
        {
            combined_messages.push(msg.clone());
        }
    }

    let is_live = active_bot.is_main && active_run.as_ref().is_some_and(ConversationRun::is_active);
    let bot_is_working = !active_bot.is_main
        && (active_agent.as_ref().is_some_and(|a| {
            matches!(
                a.mood,
                AgentMood::Focused
                    | AgentMood::Researching
                    | AgentMood::Collaborating
                    | AgentMood::WaitingApproval
            )
        }) || direct_messages.iter().any(|m| {
            m.to_agent == active_bot.id && matches!(m.state.as_str(), "pending" | "processing")
        }));
    let is_empty = if active_bot.is_main {
        combined_messages.is_empty() && pending_requests.is_empty() && !is_live
    } else {
        direct_messages.is_empty() && pending_requests.is_empty() && !bot_is_working
    };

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
        rush,
        cx,
    );

    if is_empty {
        return v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(header)
            .child(render_empty_state(&active_bot.name, rush, cx))
            .into_any_element();
    }

    let request_elements = render_pending_input_requests(view, &pending_requests, window, cx);
    let loading_older = view.loading_older();
    let has_run_error = active_bot.is_main && active_run.as_ref().is_some_and(|r| r.is_failed());
    let run_error_msg = active_run
        .as_ref()
        .filter(|r| r.is_failed())
        .and_then(|r| r.error.clone());

    let (has_older, hidden_turns, first_day_label, turn_elements) = if active_bot.is_main {
        let turns = group_messages_into_turns(&combined_messages);
        let (hidden_turns, visible_turns) = paginate_turns(&turns, view.visible_turn_limit());
        let visible_turns_owned: Vec<TranscriptTurn> = visible_turns.to_vec();
        let last_turn_id = visible_turns_owned.last().map(|t| t.id().to_owned());
        let last_user_prompt = combined_messages
            .iter()
            .rev()
            .find(|m| m.role == crate::models::ChatRole::User)
            .map(|m| m.content.clone());
        let has_older = view.older_cursor().is_some() || hidden_turns > 0;
        let first_day_label = visible_turns_owned
            .first()
            .and_then(|t| format_day_label(t.created_at()));
        let agent_notes = group_agent_notes_by_turn_index(&visible_turns_owned, &team_activity);

        let mut elements = Vec::new();
        for (ix, turn) in visible_turns_owned.iter().enumerate() {
            match turn {
                TranscriptTurn::User(msg) => elements.push(render_user_turn(msg, ix > 0, rush)),
                TranscriptTurn::Agent(agent_turn) => {
                    let is_last = last_turn_id.as_deref() == Some(agent_turn.id.as_str());
                    let allow_retry = !is_live
                        && is_last
                        && last_user_prompt.is_some()
                        && agent_turn.combined_text().is_empty();
                    if !agent_turn.combined_text().is_empty() || allow_retry {
                        elements.push(render_agent_turn(
                            agent_turn,
                            is_live && is_last,
                            !is_live && is_last,
                            last_user_prompt.clone(),
                            rush,
                            cx,
                        ));
                    }
                }
            }
            if let Some(groups) = agent_notes.get(&ix) {
                for group in groups {
                    elements.push(render_agent_message_note(
                        &group.id,
                        &group.target_agent_ids,
                        &agents,
                        "Messaged",
                        rush,
                        cx,
                    ));
                }
            }
        }
        (has_older, hidden_turns, first_day_label, elements)
    } else {
        let elements = render_peer_bot_elements(
            &active_bot,
            &direct_messages,
            &agents,
            bot_is_working,
            !request_elements.is_empty(),
            rush,
            cx,
        );
        (false, 0, None, elements)
    };

    let scroll_handle = view.transcript_scroll().clone();
    let scrolled_up = {
        let max_y = scroll_handle.max_offset().y;
        let cur_y = -scroll_handle.offset().y;
        max_y > px(40.0) && (max_y - cur_y) > px(48.0)
    };

    let older_btn_variant = ButtonCustomVariant::new(cx)
        .color(gpui::transparent_black())
        .foreground(rush.text_subtle)
        .hover(rush.hover)
        .active(rush.press);

    let jump_variant = ButtonCustomVariant::new(cx)
        .color(rush.raised)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .relative()
        .child(header)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .child(
                    div()
                        .id("chat-transcript-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&scroll_handle)
                        .child(
                            v_flex()
                                .w_full()
                                .items_center()
                                .px_6()
                                .pt_1()
                                .pb_4()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .max_w(COLUMN_MAX_WIDTH)
                                        .gap_2p5()
                                        .when(has_older, |this| {
                                            let label = if hidden_turns > 0 {
                                                format!("Load earlier messages ({hidden_turns})")
                                            } else {
                                                "Load earlier messages".to_owned()
                                            };
                                            this.child(
                                                h_flex()
                                                    .w_full()
                                                    .justify_center()
                                                    .child(
                                                        Button::new("chat-load-older")
                                                            .custom(older_btn_variant)
                                                            .small()
                                                            .loading(loading_older)
                                                            .disabled(loading_older)
                                                            .label(label)
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.load_older_history(cx);
                                                            })),
                                                    ),
                                            )
                                        })
                                        .when_some(first_day_label, |this, day| {
                                            this.child(render_day_divider(day, rush))
                                        })
                                        .children(turn_elements)
                                        .when_some(
                                            active_run
                                                .as_ref()
                                                .filter(|r| active_bot.is_main && r.is_active()),
                                            |this, run| this.child(render_active_run_bubble(run, rush)),
                                        )
                                        .when(has_run_error, |this| {
                                            this.child(render_failed_run_notice(
                                                run_error_msg.as_deref(),
                                                rush,
                                            ))
                                        })
                                        .children(request_elements),
                                ),
                        ),
                )
                .vertical_scrollbar(&scroll_handle)
                .when(scrolled_up, |this| {
                    this.child(
                        div()
                            .absolute()
                            .bottom_3()
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .rounded(RADIUS_PILL)
                                    .border_1()
                                    .border_color(rush.hair2)
                                    .child(
                                        Button::new("chat-jump-latest")
                                            .custom(jump_variant)
                                            .small()
                                            .rounded(RADIUS_PILL)
                                            .icon(IconName::ArrowDown)
                                            .label("Latest")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.scroll_to_bottom(cx);
                                            })),
                                    ),
                            ),
                    )
                }),
        )
        .into_any_element()
}

fn render_transcript_header(
    view: &ChatView,
    agent: Option<&crate::models::AgentSummary>,
    bot_id: &str,
    bot_name: &str,
    active_run: Option<&ConversationRun>,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let toggle_variant = ButtonCustomVariant::new(cx)
        .color(gpui::transparent_black())
        .foreground(rush.text_muted)
        .hover(rush.fill)
        .active(rush.selection);

    h_flex()
        .w_full()
        .h(px(46.0))
        .flex_shrink_0()
        .px_4()
        .relative()
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .rounded(RADIUS_PILL)
                .bg(rush.item)
                .child(render_bot_avatar(agent, bot_id, 18.0, cx))
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(bot_name.to_owned()),
                )
                .when_some(active_run.filter(|r| r.is_active()), |this, run| {
                    let dot_color = if matches!(
                        run.state.as_str(),
                        "awaiting_approval" | "awaiting_input"
                    ) {
                        rush.attention_fill
                    } else {
                        rush.accent
                    };
                    this.child(
                        div()
                            .size(px(6.0))
                            .rounded(RADIUS_PILL)
                            .bg(dot_color),
                    )
                }),
        )
        .when(!view.inspector_open(), |this| {
            this.child(
                div().absolute().right_4().child(
                    Button::new("chat-open-inspector")
                        .custom(toggle_variant)
                        .w(px(28.0))
                        .h(px(28.0))
                        .p_0()
                        .rounded(RADIUS_PILL)
                        .tooltip("About bot")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_inspector(cx);
                        }))
                        .child(Icon::new(IconName::Info).size(px(15.0))),
                ),
            )
        })
        .into_any_element()
}

fn render_empty_state(
    bot_name: &str,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .px_6()
        .child(
            v_flex()
                .w_full()
                .max_w(px(560.0))
                .items_center()
                .gap_5()
                .child(
                    v_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(TYPE_TITLE)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(format!("Message {bot_name}")),
                        )
                        .child(
                            div()
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.text_muted)
                                .child("Start a conversation or pick a prompt below."),
                        ),
                )
                .child(
                    v_flex().w_full().gap_2().children(
                        STARTER_PROMPTS
                            .iter()
                            .enumerate()
                            .map(|(ix, prompt)| {
                                let text = (*prompt).to_owned();
                                div()
                                    .id(gpui::SharedString::from(format!("starter-prompt-{ix}")))
                                    .w_full()
                                    .px_3p5()
                                    .py_2p5()
                                    .rounded(RADIUS_LG)
                                    .bg(rush.item)
                                    .hover(|s| s.bg(rush.fill))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.populate_composer(text.clone(), window, cx);
                                    }))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .text_size(TYPE_BODY)
                                                    .text_color(rush.text)
                                                    .child(*prompt),
                                            )
                                            .child(
                                                Icon::new(IconName::ArrowRight)
                                                    .small()
                                                    .text_color(rush.icon),
                                            ),
                                    )
                            }),
                    ),
                ),
        )
        .into_any_element()
}
