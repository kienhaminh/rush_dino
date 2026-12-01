//! Main's chat on the design file: your messages, the tools each reply called as steps, the reply,
//! open questions, and the composer. A failed send shows here and keeps its text.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, button::{Button, ButtonVariants as _}, h_flex,
    input::Textarea, text::TextView, v_flex,
};

use super::DesignSpaceView;
use crate::models::chat::ChatRole;
use crate::models::space_design::{step_label, strip_design_header};
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::spaces::mission_feed::{find_agent, question_card};

impl DesignSpaceView {
    pub(crate) fn render_chat(&mut self, main: &str, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (messages, requests, working, busy, error, agents) = {
            let state = self.app_state.read(cx);
            let page = &state.space_pages.design;
            let messages: Vec<_> = page.thread.by_id.values().filter(|m| matches!(m.role, ChatRole::User | ChatRole::Assistant)).cloned().collect();
            let requests = page.thread.state.as_ref().map(|s| s.pending_input_requests.clone()).unwrap_or_default();
            (messages, requests, page.working(), page.busy, page.send_error.clone(), state.agents.clone())
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        if messages.is_empty() && !working {
            rows.push(
                div()
                    .py_2()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(format!("Ask {main} to draw a frame, try another option or follow your DESIGN.md. The selected page and frame go with your message."))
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
                                .max_w(px(230.0))
                                .px_3()
                                .py(px(7.0))
                                .rounded(px(16.0))
                                .bg(rush.user_bubble)
                                .text_color(rush.on_user_bubble)
                                .text_size(TYPE_SECONDARY)
                                .child(strip_design_header(&m.content).to_owned()),
                        )
                        .into_any_element(),
                );
                continue;
            }
            for call in m.tool_calls.iter().flatten() {
                rows.push(step(rush.success, step_label(&call.name), rush));
            }
            let content = m.display_content();
            if !content.trim().is_empty() {
                rows.push(
                    div()
                        .max_w(px(250.0))
                        .px_3()
                        .py_2()
                        .rounded(px(14.0))
                        .bg(rush.item)
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(TextView::markdown(SharedString::from(format!("design-md-{}", m.id)), content).on_link_click(|href, _, _, _| {
                            if href.starts_with("http://") || href.starts_with("https://") {
                                let _ = open::that(href.as_ref());
                            }
                        }))
                        .into_any_element(),
                );
            }
        }
        for (ix, request) in requests.iter().enumerate() {
            rows.push(question_card(self, "design", request, ix == 0, rush, window, cx));
        }
        if working {
            rows.push(step(rush.accent, format!("{main} is working on this file…"), rush));
        }

        let len = rows.len();
        if len != self.feed.len {
            self.feed.len = len;
            self.feed.scroll.scroll_to_bottom();
        }
        let has_text = !self.composer.read(cx).value().trim().is_empty();

        v_flex()
            .size_full()
            .border_t_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px_3()
                    .gap_2()
                    .child(render_bot_avatar(find_agent(&agents, "main"), "main", 22.0, cx))
                    .child(div().text_size(TYPE_SECONDARY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(main.to_owned()))
                    .child(div().ml_auto().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(if working { "Working…" } else { "Main" })),
            )
            .child(
                div()
                    .id("design-chat-feed")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.feed.scroll)
                    .overflow_y_scroll()
                    .child(v_flex().px_3().pt_0p5().pb(px(10.0)).gap_1p5().children(rows)),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .px_3()
                    .pt(px(10.0))
                    .pb_3()
                    .children(error.map(|e| div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(e)))
                    .child(
                        v_flex()
                            .gap_2()
                            .px_3()
                            .pt_2p5()
                            .pb_2()
                            .rounded(px(18.0))
                            .border_1()
                            .border_color(rush.hair)
                            .bg(rush.surface)
                            .child(div().text_size(TYPE_BODY).text_color(rush.text).child(Textarea::new(&self.composer).appearance(false).bordered(false)))
                            .child(
                                h_flex().child(
                                    div().ml_auto().child(
                                        Button::new("design-send")
                                            .primary()
                                            .w(px(28.0))
                                            .h(px(28.0))
                                            .p_0()
                                            .rounded(RADIUS_PILL)
                                            .tooltip(if working { "Steer" } else { "Send" })
                                            .disabled(!has_text || busy)
                                            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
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
