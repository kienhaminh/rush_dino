use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    h_flex,
    input::{Input, Textarea},
    scroll::ScrollableElement as _,
    v_flex,
};

use crate::models::{AgentSummary, ConversationSummary};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_CONTROL_SM, RADIUS_LG, RADIUS_MD, RADIUS_SM, RADIUS_TRACK,
    RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, field_area, field_control,
    icon_button, primary_button, secondary_button, section_label,
};
use crate::views::chat::presence::{
    BotPresence, main_has_pending_question, render_presence_avatar, repaint_after, settle_presence,
};
use crate::views::chat::helpers::filter_conversations;
use crate::views::chat::view::ChatView;
use crate::views::spaces::helpers::display_space_name;

/// Sentence-case label for a conversation source key (`desktop` → `Desktop`).
fn conversation_source_label(source: &str) -> String {
    display_space_name(&source.replace(['_', '-'], " "))
}

/// Left page-sidebar-width Bots & Conversations sidebar:
/// top-right Search + New Bot buttons, hero blue Dino avatar, and flat scrollable peer bots list.
/// Home sidebar width.
const SIDEBAR_WIDTH: f32 = crate::theme::PAGE_SIDEBAR_WIDTH;

pub(super) const PEER_AVATAR_SIZE: f32 = 56.0;
const MAIN_AVATAR_SIZE: f32 = PEER_AVATAR_SIZE * 1.5;

pub fn render_sidebar(
    view: &ChatView,
    window: &mut Window,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let hover = window.use_keyed_state("roster-hovered-bot", cx, |_, _| None::<SharedString>);
    let hovered = hover.read(cx).clone();
    let track_hover = |bot_id: SharedString| {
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
    let rush = cx.rush_theme().bot_sidebar();
    let app_state = view.app_state().read(cx);
    let active_bot_id = app_state
        .active_bot_id
        .as_deref()
        .unwrap_or("main")
        .to_owned();
    let active_conv_id = app_state.active_conversation_id.clone();

    let search_query = view.search_input().read(cx).value().to_string();
    let query_lower = search_query.trim().to_ascii_lowercase();

    let main_agent = app_state.agents.iter().find(|a| a.id == "main");
    let main_name = main_agent
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Dino".to_owned());

    let mut peers: Vec<&AgentSummary> = app_state
        .agents
        .iter()
        .filter(|a| a.id != "main")
        .filter(|a| {
            query_lower.is_empty()
                || a.name.to_ascii_lowercase().contains(&query_lower)
                || a.id.to_ascii_lowercase().contains(&query_lower)
                || a.description.to_ascii_lowercase().contains(&query_lower)
        })
        .collect();
    // With no search, bots show in team order: each manager followed by the bots that report
    // to it, indented one step per level. A search lists matches flat, by name.
    let depth_of: std::collections::HashMap<String, usize> = if query_lower.is_empty() {
        let ordered = crate::models::team_order(&app_state.agents, &peers);
        peers = ordered.iter().map(|(a, _)| *a).collect();
        ordered.into_iter().map(|(a, d)| (a.id.clone(), d)).collect()
    } else {
        peers.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Default::default()
    };

    // Presence per bot: Main from its live run, peers from messages they are working on.
    let main_raw = {
        let state = app_state.conversation_state.as_ref();
        if state.is_some_and(main_has_pending_question)
            || main_agent.is_some_and(|a| a.pending_approval_count > 0)
        {
            BotPresence::Waiting
        } else {
            BotPresence::of_run(
                state
                    .and_then(|s| s.active_run.as_ref())
                    .filter(|r| r.is_active() || r.is_failed()),
                app_state.live_draft.as_ref().is_some_and(|d| !d.text.is_empty()),
            )
        }
    };
    let main_tool: Option<String> = app_state
        .conversation_state
        .as_ref()
        .and_then(|s| s.active_run.as_ref())
        .and_then(|r| r.active_tool.clone());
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
    let main_presence = settle("main", main_raw);
    let peer_presence: std::collections::HashMap<String, BotPresence> = peers
        .iter()
        .map(|a| {
            let raw = BotPresence::of_peer(a, working_peers.contains(&a.id));
            (a.id.clone(), settle(&a.id, raw))
        })
        .collect();
    drop(settle);

    let conversations: Vec<ConversationSummary> = if view.search_open() && !query_lower.is_empty()
    {
        filter_conversations(&app_state.conversations, &search_query)
            .into_iter()
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    // The roster owns its canvas from the header through the scrolling rows.
    let sidebar = v_flex()
        .bg(rush.chrome)
        .w(px(SIDEBAR_WIDTH))
        .h_full()
        .flex_shrink_0()
        .child(
            // Window header row (traffic lights on the left): Search & New Bot on the right.
            window_drag(h_flex().id("home-sidebar-header"))
                .w_full()
                .h(WINDOW_HEADER_HEIGHT)
                .flex_shrink_0()
                .pl_4()
                .pr_2()
                .items_center()
                .justify_end()
                .gap_0p5()
                .child(
                    // 28px (DESIGN default icon button); capture clicks target this geometry.
                    icon_button("home-search-toggle")
                        .w(px(28.0))
                        .h(px(28.0))
                        .p_0()
                        .rounded(RADIUS_SM)
                        .tooltip("Search bots and chats")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_search(window, cx);
                        }))
                        .child(Icon::new(IconName::Search).size(px(16.0))),
                )
                .child(
                    icon_button("home-new-bot")
                        .w(px(28.0))
                        .h(px(28.0))
                        .p_0()
                        .rounded(RADIUS_SM)
                        .tooltip("New bot")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_bot_editor(window, cx);
                        }))
                        .child(Icon::new(IconName::Plus).size(px(16.0))),
                ),
        )
        .when(view.search_open(), |this| {
            this.child(
                div().px_3().pb_2().child(
                    field_control(Input::new(view.search_input()))
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small().text_color(rush.icon)),
                ),
            )
        })
        .child({
            let main_selected = active_bot_id == "main";
            // Main bot tile: a compact square centered above the scrolling bot
            // list; only the tile is clickable/highlighted, and the name alone
            // marks it (no "Main" caption).
            h_flex()
                .flex_shrink_0()
                .w_full()
                .mb_3()
                .justify_center()
                .child(
                    v_flex()
                        .id("home-hero-dino")
                        .w(px(MAIN_AVATAR_SIZE + 24.0))
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .px_1()
                        .py_2()
                        .rounded(RADIUS_LG)
                        .cursor_pointer()
                        .when(main_selected, |this| this.bg(rush.selection))
                        .when(!main_selected, |this| this.hover(|s| s.bg(rush.fill)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_bot("main".to_owned(), cx);
                        }))
                        .on_hover(track_hover("main".into()))
                        .child(render_presence_avatar(
                            "roster-avatar-main",
                            main_agent,
                            "main",
                            MAIN_AVATAR_SIZE,
                            main_presence,
                            main_tool.as_deref(),
                            hovered.as_deref() == Some("main"),
                        ))
                        .child(
                            div()
                                .w_full()
                                .text_center()
                                .truncate()
                                .text_size(TYPE_MICRO)
                                .line_height(px(16.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(main_name),
                        ),
                )
        })
        .child(
            div().flex_1().min_h_0().w_full().child(
                v_flex()
                    .id("home-bots-scroll")
                    .w_full()
                    .px_2()
                    .pt_1()
                    .pb_3()
                    .gap_0p5()
                    .overflow_y_scrollbar()
                    .when(peers.is_empty(), |this| {
                        this.child(
                            div()
                                .px_2()
                                .py_3()
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.text_subtle)
                                .child(if query_lower.is_empty() {
                                    "No peer bots yet"
                                } else {
                                    "No matching bots"
                                }),
                        )
                    })
                    .children(peers.into_iter().map(|agent| {
                        let id = agent.id.clone();
                        let selected = id == active_bot_id;
                        let presence =
                            peer_presence.get(&id).copied().unwrap_or(BotPresence::Idle);
                        let preview = if presence.needs_you() {
                            presence.status_line(None)
                        } else if !agent.description.trim().is_empty() {
                            agent.description.trim().to_owned()
                        } else if agent.space_lead {
                            match agent.space_id.as_deref().filter(|s| !s.is_empty()) {
                                Some(space) => {
                                    format!("Space lead · {}", display_space_name(space))
                                }
                                None => "Space lead".to_owned(),
                            }
                        } else {
                            "Peer bot".to_owned()
                        };

                        let indent = depth_of.get(&id).copied().unwrap_or(1).saturating_sub(1);
                        let row_group = SharedString::from(format!("peer-bot-row-{id}"));
                        let avatar_id = SharedString::from(format!("roster-avatar-{id}"));
                        h_flex()
                            .id(row_group)
                            .on_hover(track_hover(agent.id.clone().into()))
                            .w_full()
                            .items_center()
                            .gap(px(8.0))
                            .px_2()
                            .py_1()
                            .when(indent > 0, |this| this.pl(px(8.0 + 18.0 * indent as f32)))
                            .rounded(RADIUS_MD)
                            .cursor_pointer()
                            .bg(if selected {
                                rush.selection
                            } else {
                                gpui::transparent_black()
                            })
                            .when(!selected, |this| this.hover(move |s| s.bg(rush.fill)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_bot(id.clone(), cx);
                            }))
                            .child(render_presence_avatar(
                                avatar_id,
                                Some(agent),
                                &agent.id,
                                PEER_AVATAR_SIZE,
                                presence,
                                None,
                                hovered.as_deref() == Some(agent.id.as_str()),
                            ))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_BODY)
                                            .line_height(px(20.0))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rush.text)
                                            .child(agent.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_SECONDARY)
                                            .line_height(px(18.0))
                                            .text_color(rush.text_muted)
                                            .child(preview),
                                    ),
                            )
                    }))
                    .when(!conversations.is_empty(), |this| {
                        this.child(section_label("Conversations", &rush).pt_3().pb_1().px_2())
                        .children(conversations.into_iter().map(|conv| {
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
                                .rounded(RADIUS_MD)
                                .cursor_pointer()
                                .bg(if selected {
                                    rush.selection
                                } else {
                                    gpui::transparent_black()
                                })
                                .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_bot("main".to_owned(), cx);
                                    this.select_conversation(conv_id.clone(), cx);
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
                        }))
                    }),
            ),
        )
        .into_any_element();
    repaint_after(wake, cx);
    sidebar
}

pub fn render_bot_editor_overlay(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let editor = view.bot_editor()?;
    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let title = "New bot";

    let space_choices: Vec<(String, String)> = std::iter::once((String::new(), "None".to_owned()))
        .chain(
            app_state
                .spaces
                .iter()
                .map(|s| (s.id.clone(), display_space_name(&s.id))),
        )
        .collect();

    Some(
        div()
            .id("bot-editor-backdrop")
            .absolute()
            .inset_0()
            .bg(rush.chrome.alpha(0.65))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_bot_editor(cx);
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_bot_editor(cx);
                }
            }))
            .child(
                v_flex()
                    .id("bot-editor-modal")
                    .w(px(460.0))
                    .max_h_full()
                    .p_6()
                    .gap_3()
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(TYPE_TITLE)
                                    .line_height(px(26.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(title),
                            )
                            .child(
                                icon_button("bot-editor-close")
                                    .tooltip("Close")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_bot_editor(cx);
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(14.0))),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("bot-editor-body")
                            .flex_1()
                            .min_h_0()
                            .gap_3()
                            .overflow_y_scrollbar()
                            .when_some(editor.error.clone(), |this, err| {
                        this.child(
                            h_flex()
                                .w_full()
                                .items_start()
                                .gap_2()
                                .text_size(TYPE_SECONDARY)
                                .line_height(px(18.0))
                                .text_color(rush.danger)
                                .child(
                                    div().pt(px(2.0)).child(
                                        Icon::new(IconName::TriangleAlert)
                                            .size(px(14.0))
                                            .text_color(rush.danger),
                                    ),
                                )
                                .child(div().flex_1().min_w_0().child(err)),
                        )
                    })
                    .child(field_row("Name", field_control(Input::new(&editor.name_input)), rush))
                    .child(field_row(
                        "Display name",
                        field_control(Input::new(&editor.display_name_input)),
                        rush,
                    ))
                    .child(field_row(
                        "Description",
                        field_control(Input::new(&editor.description_input)),
                        rush,
                    ))
                    .child(field_row("Model", field_control(Input::new(&editor.model_input)), rush))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text_muted)
                                    .child("Space"),
                            )
                            .child(
                                // Segmented-control look (DESIGN.md): 7px `fill` track, 5px
                                // segments, chosen one on `raised` + `hair` + `shadowControl`.
                                // Hand-built because space names are runtime strings.
                                h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .p(px(2.0))
                                    .gap(px(2.0))
                                    .rounded(RADIUS_TRACK)
                                    .bg(rush.fill)
                                    .children(space_choices.into_iter().enumerate().map(
                                        |(ix, (sid, label))| {
                                            let active = editor.space_id == sid;
                                            h_flex()
                                                .id(SharedString::from(format!(
                                                    "editor-space-{ix}"
                                                )))
                                                .items_center()
                                                .h(px(24.0))
                                                .px_2p5()
                                                .rounded(RADIUS_CONTROL_SM)
                                                .border_1()
                                                .border_color(gpui::transparent_black())
                                                .cursor_pointer()
                                                .text_size(TYPE_MICRO)
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .when(active, |this| {
                                                    this.bg(rush.raised)
                                                        .text_color(rush.text)
                                                        .border_color(rush.hair)
                                                        .shadow(rush.shadow_control())
                                                })
                                                .when(!active, |this| {
                                                    this.text_color(rush.text_muted)
                                                        .hover(|s| s.text_color(rush.text))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.set_editor_space(sid.clone(), cx);
                                                }))
                                                .child(label)
                                        },
                                    )),
                            ),
                    )
                    .child(field_row(
                        "System prompt",
                        field_area(Textarea::new(&editor.system_prompt_input)),
                        rush,
                    )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .pt_1()
                            .child(
                                secondary_button("bot-editor-cancel")
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_bot_editor(cx);
                                    })),
                            )
                            .child(
                                primary_button("bot-editor-save")
                                    .loading(editor.saving)
                                    .disabled(editor.saving)
                                    .label("Create bot")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_bot_editor(cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn field_row(label: &'static str, input: impl IntoElement, rush: RushTheme) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .child(
            div()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_muted)
                .child(label),
        )
        .child(input)
        .into_any_element()
}
