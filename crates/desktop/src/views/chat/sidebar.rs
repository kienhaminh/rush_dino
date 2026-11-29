use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    scroll::ScrollableElement as _,
    v_flex,
};

use crate::fonts::mono_font;
use crate::models::{AgentSummary, ConversationSummary};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::chat::helpers::{active_bot_option, build_bot_options, filter_conversations};
use crate::views::chat::view::ChatView;

/// Left `268px` Bots & Conversations sidebar matching `HomeBotsSidebar.tsx`:
/// top-right Search + New Bot buttons, hero blue Dino avatar, and flat scrollable peer bots list.
pub fn render_sidebar(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let active_bot_id = app_state
        .active_bot_id
        .as_deref()
        .unwrap_or("main")
        .to_owned();
    let active_conv_id = app_state.active_conversation_id.clone();

    let search_query = view.search_input().read(cx).value().to_string();
    let query_lower = search_query.trim().to_ascii_lowercase();

    let main_agent = app_state.agents.iter().find(|a| a.id == "main").cloned();
    let main_name = main_agent
        .as_ref()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "Dino".to_owned());

    let mut peers: Vec<AgentSummary> = app_state
        .agents
        .iter()
        .filter(|a| a.id != "main")
        .filter(|a| {
            query_lower.is_empty()
                || a.name.to_ascii_lowercase().contains(&query_lower)
                || a.id.to_ascii_lowercase().contains(&query_lower)
                || a.description.to_ascii_lowercase().contains(&query_lower)
        })
        .cloned()
        .collect();
    peers.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });

    let conversations: Vec<ConversationSummary> = if view.search_open() && !query_lower.is_empty()
    {
        filter_conversations(&app_state.conversations, &search_query)
            .into_iter()
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    let bot_options = build_bot_options(&app_state.agents);
    let _active_option = active_bot_option(&bot_options, Some(&active_bot_id));

    let quiet_icon_btn = ButtonCustomVariant::new(cx)
        .color(gpui::transparent_black())
        .foreground(rush.text_muted)
        .hover(rush.fill)
        .active(rush.selection);

    let _main_selected = active_bot_id == "main";

    v_flex()
        .w(px(268.0))
        .h_full()
        .flex_shrink_0()
        .bg(rush.canvas)
        .border_r_1()
        .border_color(rush.hair)
        .child(
            // Top-right Search & New Bot actions
            h_flex()
                .w_full()
                .h(px(40.0))
                .px_3()
                .items_center()
                .justify_end()
                .gap_1()
                .child(
                    Button::new("home-search-toggle")
                        .custom(quiet_icon_btn)
                        .w(px(28.0))
                        .h(px(28.0))
                        .p_0()
                        .rounded(RADIUS_MD)
                        .tooltip("Search bots & chats")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_search(window, cx);
                        }))
                        .child(Icon::new(IconName::Search).size(px(15.0))),
                )
                .child(
                    Button::new("home-new-bot")
                        .custom(quiet_icon_btn)
                        .w(px(28.0))
                        .h(px(28.0))
                        .p_0()
                        .rounded(RADIUS_MD)
                        .tooltip("New bot")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_bot_editor(window, cx);
                        }))
                        .child(Icon::new(IconName::Plus).size(px(15.0))),
                ),
        )
        .when(view.search_open(), |this| {
            this.child(
                div().px_3().pb_2().child(
                    Input::new(view.search_input())
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small().text_color(rush.icon)),
                ),
            )
        })
        .child(
            div().flex_1().min_h_0().w_full().child(
                v_flex()
                    .id("home-bots-scroll")
                    .w_full()
                    .px_3()
                    .pb_4()
                    .gap_1()
                    .overflow_y_scrollbar()
                    .child(
                        // Hero Dino block
                        v_flex()
                            .id("home-hero-dino")
                            .w_full()
                            .items_center()
                            .justify_center()
                            .py_3()
                            .mb_2()
                            .rounded(RADIUS_LG)
                            .cursor_pointer()
                            .hover(|s| s.bg(rush.hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.select_bot("main".to_owned(), cx);
                            }))
                            .child(render_bot_avatar(main_agent.as_ref(), "main", 64.0, cx))
                            .child(
                                div()
                                    .mt_2p5()
                                    .text_size(TYPE_HEADLINE)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(main_name),
                            ),
                    )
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
                        let preview = if !agent.description.trim().is_empty() {
                            agent.description.trim().to_owned()
                        } else if agent.space_lead {
                            format!(
                                "Space Lead · {}",
                                agent.space_id.as_deref().unwrap_or("space")
                            )
                        } else {
                            "Peer bot".to_owned()
                        };

                        h_flex()
                            .id(SharedString::from(format!("peer-bot-row-{id}")))
                            .w_full()
                            .items_center()
                            .gap_2p5()
                            .px_2p5()
                            .py_2()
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
                            .child(render_bot_avatar(Some(&agent), &agent.id, 30.0, cx))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(TYPE_SECONDARY)
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(rush.text)
                                                    .child(agent.name.clone()),
                                            )
                                            .when(agent.space_lead, |this| {
                                                this.child(
                                                    div()
                                                        .size(px(5.0))
                                                        .flex_shrink_0()
                                                        .rounded(RADIUS_PILL)
                                                        .bg(rush.accent),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.text_muted)
                                            .child(preview),
                                    ),
                            )
                    }))
                    .when(!conversations.is_empty(), |this| {
                        this.child(
                            div()
                                .pt_3()
                                .pb_1()
                                .px_2()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Conversations"),
                        )
                        .children(conversations.into_iter().map(|conv| {
                            let conv_id = conv.id.clone();
                            let selected = conv_id == active_conv_id;
                            let title = conv.display_title();
                            h_flex()
                                .id(SharedString::from(format!("search-conv-{conv_id}")))
                                .w_full()
                                .items_center()
                                .justify_between()
                                .px_2p5()
                                .py_1p5()
                                .rounded(RADIUS_MD)
                                .cursor_pointer()
                                .bg(if selected {
                                    rush.selection
                                } else {
                                    gpui::transparent_black()
                                })
                                .hover(|s| s.bg(rush.fill))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_conversation(conv_id.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .font(mono_font(gpui::FontWeight::NORMAL))
                                        .text_size(px(10.5))
                                        .text_color(rush.text_subtle)
                                        .child(conv.source),
                                )
                        }))
                    }),
            ),
        )
        .into_any_element()
}

pub fn render_bot_editor_overlay(
    view: &ChatView,
    _window: &mut Window,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let editor = view.bot_editor()?;
    let rush = *cx.rush_theme();
    let app_state = view.app_state().read(cx);
    let is_editing = editor.editing_id.is_some();
    let title = if is_editing {
        "Edit bot"
    } else {
        "New bot"
    };

    let space_choices: Vec<String> = std::iter::once(String::new())
        .chain(app_state.spaces.iter().map(|s| s.id.clone()))
        .collect();

    let close_variant = ButtonCustomVariant::new(cx)
        .color(rush.fill)
        .foreground(rush.text_muted)
        .hover(rush.selection)
        .active(rush.selection);

    let secondary_variant = ButtonCustomVariant::new(cx)
        .color(rush.surface)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);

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
            .child(
                v_flex()
                    .id("bot-editor-modal")
                    .w(px(460.0))
                    .max_h_full()
                    .p_5()
                    .gap_3()
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .border_1()
                    .border_color(rush.hair2)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(TYPE_HEADLINE)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(title),
                            )
                            .child(
                                Button::new("bot-editor-close")
                                    .custom(close_variant)
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .p_0()
                                    .rounded(RADIUS_PILL)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_bot_editor(cx);
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(14.0))),
                            ),
                    )
                    .when_some(editor.error.clone(), |this, err| {
                        this.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(RADIUS_MD)
                                .bg(rush.danger_surface)
                                .text_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(err),
                        )
                    })
                    .child(field_row("Name", Input::new(&editor.name_input).small(), rush))
                    .child(field_row(
                        "Display name",
                        Input::new(&editor.display_name_input).small(),
                        rush,
                    ))
                    .child(field_row(
                        "Description",
                        Input::new(&editor.description_input).small(),
                        rush,
                    ))
                    .child(field_row("Model", Input::new(&editor.model_input).small(), rush))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child("Space"),
                            )
                            .child(
                                h_flex().flex_wrap().gap_1().children(
                                    space_choices.into_iter().map(|sid| {
                                        let active = editor.space_id == sid;
                                        let label = if sid.is_empty() {
                                            "None".to_owned()
                                        } else {
                                            sid.clone()
                                        };
                                        div()
                                            .id(SharedString::from(format!("editor-space-{label}")))
                                            .px_2()
                                            .py_0p5()
                                            .rounded(RADIUS_MD)
                                            .cursor_pointer()
                                            .bg(if active { rush.selection } else { rush.fill })
                                            .text_size(TYPE_MICRO)
                                            .text_color(if active { rush.text } else { rush.text_muted })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_editor_space(sid.clone(), cx);
                                            }))
                                            .child(label)
                                    }),
                                ),
                            ),
                    )
                    .child(field_row(
                        "System prompt",
                        Textarea::new(&editor.system_prompt_input),
                        rush,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .pt_1()
                            .child(
                                Button::new("bot-editor-cancel")
                                    .custom(secondary_variant)
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_bot_editor(cx);
                                    })),
                            )
                            .child(
                                Button::new("bot-editor-save")
                                    .primary()
                                    .small()
                                    .loading(editor.saving)
                                    .disabled(editor.saving)
                                    .label(if is_editing { "Save changes" } else { "Create bot" })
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
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(label),
        )
        .child(input)
        .into_any_element()
}
