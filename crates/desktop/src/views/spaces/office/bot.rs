//! Dino beside a live page (docs/features/office.md, Dino on the page): the page's conversation
//! with Main, open questions, and the composer that asks or steers.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, button::{Button, ButtonVariants as _}, h_flex,
    input::Textarea, text::TextView, v_flex,
};

use super::OfficeSpaceView;
use crate::models::chat::ChatRole;
use crate::models::space_office::{office_link_page_id, page_title, strip_page_header};
use crate::theme::{RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::spaces::mission_feed::{find_agent, question_card};

impl OfficeSpaceView {
    pub(crate) fn render_bot(&mut self, main: &str, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (title, messages, requests, working, busy, error, agents) = {
            let state = self.app_state.read(cx);
            let page = &state.space_pages.office;
            let title = page.shown_page().map(|p| page_title(&p.summary.title).to_owned()).unwrap_or_default();
            let messages: Vec<_> = page
                .thread
                .by_id
                .values()
                .filter(|m| matches!(m.role, ChatRole::User | ChatRole::Assistant))
                .cloned()
                .collect();
            let requests = page.thread.state.as_ref().map(|s| s.pending_input_requests.clone()).unwrap_or_default();
            (title, messages, requests, page.working(), page.busy, page.ask_error.clone(), state.agents.clone())
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        if messages.is_empty() && !working {
            rows.push(
                div()
                    .px_0p5()
                    .pt_2()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child(if title.is_empty() {
                        "Ask about this page.".to_owned()
                    } else {
                        format!("Ask about “{title}”.")
                    })
                    .into_any_element(),
            );
        }
        for m in &messages {
            if m.role == ChatRole::User {
                rows.push(
                    h_flex()
                        .justify_end()
                        .child(
                            div()
                                .max_w(px(240.0))
                                .px_3()
                                .py(px(7.0))
                                .rounded(px(16.0))
                                .bg(rush.user_bubble)
                                .text_color(rush.on_user_bubble)
                                .text_size(TYPE_SECONDARY)
                                .child(strip_page_header(&m.content).to_owned()),
                        )
                        .into_any_element(),
                );
                continue;
            }
            for call in m.tool_calls.iter().flatten() {
                rows.push(step(rush.success, format!("Used {}", call.name), rush));
            }
            let content = m.display_content();
            if !content.trim().is_empty() {
                rows.push(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(14.0))
                        .bg(rush.item)
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(TextView::markdown(SharedString::from(format!("office-md-{}", m.id)), content).on_link_click({
                            let view = cx.entity().downgrade();
                            move |href, _, _, cx| {
                                if let Some(id) = office_link_page_id(href) {
                                    let _ = view.update(cx, |this, cx| this.open_page(&id, cx));
                                } else if href.starts_with("http://") || href.starts_with("https://") {
                                    let _ = open::that(href.as_ref());
                                }
                            }
                        }))
                        .into_any_element(),
                );
            }
        }
        for (ix, request) in requests.iter().enumerate() {
            rows.push(question_card(self, "office", request, ix == 0, rush, window, cx));
        }
        if working {
            rows.push(step(rush.accent, format!("{main} is working…"), rush));
        }
        if let Some(err) = error {
            rows.push(div().px_0p5().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err).into_any_element());
        }

        let len = rows.len();
        if len != self.feed.len {
            self.feed.len = len;
            self.feed.scroll.scroll_to_bottom();
        }
        let has_text = !self.composer.read(cx).value().trim().is_empty();
        let main_agent = find_agent(&agents, "main");

        v_flex()
            .size_full()
            .border_l_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .child(
                crate::shell::window_drag(h_flex().id("office-bot-header"))
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px(px(14.0))
                    .gap_2()
                    .child(render_bot_avatar(main_agent, "main", 22.0, cx))
                    .child(div().text_size(TYPE_SECONDARY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(main.to_owned()))
                    .child(div().ml_auto().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("On this page")),
            )
            .child(
                div()
                    .id("office-bot-feed")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.feed.scroll)
                    .overflow_y_scroll()
                    .child(v_flex().px(px(14.0)).pt_1().pb_3().gap_1p5().children(rows)),
            )
            .child(
                div().flex_shrink_0().px_3().pt(px(10.0)).pb_3().child(
                    v_flex()
                        .gap_2()
                        .px_3()
                        .pt_2p5()
                        .pb_2()
                        .rounded(RADIUS_LG)
                        .border_1()
                        .border_color(rush.hair)
                        .bg(rush.surface)
                        .child(div().text_size(TYPE_BODY).text_color(rush.text).child(Textarea::new(&self.composer).appearance(false).bordered(false)))
                        .child(
                            h_flex().child(
                                div().ml_auto().child(
                                    Button::new("office-send")
                                        .primary()
                                        .w(px(28.0))
                                        .h(px(28.0))
                                        .p_0()
                                        .rounded(RADIUS_PILL)
                                        .tooltip(if working { "Steer" } else { "Send" })
                                        .disabled(!has_text || busy)
                                        .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx)))
                                        .child(Icon::new(IconName::ArrowUp).size(px(15.0))),
                                ),
                            ),
                        ),
                ),
            )
            .into_any_element()
    }
}

fn step(dot: gpui::Hsla, text: String, rush: RushTheme) -> AnyElement {
    h_flex()
        .gap_1p5()
        .px_0p5()
        .py_0p5()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(dot))
        .child(text)
        .into_any_element()
}
