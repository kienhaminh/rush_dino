//! Mirror the chat header and bot inspector. The group name opens the roster and shared work.
use super::*;
use crate::shell::{stops_window_drag, window_drag};
use crate::theme::{
    ICON_LG, ICON_MD, ICON_TILE, RADIUS_PILL, SmoothHoverExt as _, TYPE_HEADLINE, TYPE_MICRO,
    TypeScale as _, icon_button, toolbar_title,
};
use crate::views::inspector_box::{INSPECTOR_ROW_HEIGHT, INSPECTOR_ROW_PAD_X, inspector_section};
use gpui::{App, relative};
use gpui_component::scroll::ScrollableElement as _;
use gpui_kit_assets::IconName as KitIcon;

impl GroupsView {
    fn portraits(&self, group: &Group, size: f32, cx: &App) -> AnyElement {
        let agents = &self.app_state.read(cx).agents;
        let rush = *cx.rush_theme();
        h_flex()
            .items_center()
            .flex_shrink_0()
            .children(group.members.iter().take(3).enumerate().map(|(i, m)| {
                let agent = agents.iter().find(|bot| bot.id == m.id);
                div()
                    .flex()
                    .when(i > 0, |v| v.ml(px(-size * STACK_OVERLAP_SHARE)))
                    .child(render_stacked_bot_avatar(
                        agent,
                        &m.id,
                        size,
                        rush.canvas,
                        cx,
                    ))
            }))
            .into_any_element()
    }

    pub(super) fn group_header(
        &self,
        group: &Group,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rush = *cx.rush_theme();
        let pad = crate::shell::row_start(px(16.), self.app_state.read(cx), window);
        window_drag(h_flex().id("group-header"))
            .w_full()
            .h(crate::shell::WINDOW_HEADER_HEIGHT + px(10.))
            .flex_shrink_0()
            .pt(px(10.))
            .pl(pad)
            .pr_4()
            .items_center()
            .justify_center()
            .child(
                stops_window_drag(h_flex().id("group-profile"))
                    .h(px(44.))
                    .max_w_full()
                    .min_w_0()
                    .items_center()
                    .pl_1p5()
                    .pr_2()
                    .rounded(RADIUS_PILL)
                    .bg(rush.surface.opacity(0.86))
                    .border_1()
                    .border_color(rush.accent.opacity(0.5))
                    .shadow(rush.shadow_control())
                    .cursor_pointer()
                    .smooth()
                    .hover_bg(rush.surface)
                    .hover_border(rush.accent)
                    .active_bg(rush.selection)
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new("Group details").build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector = !this.inspector;
                        cx.notify();
                    }))
                    .child(self.portraits(group, 31., cx))
                    .child(
                        toolbar_title(div())
                            .ml_2()
                            .min_w_0()
                            .truncate()
                            .text_color(rush.text)
                            .child(group.title.clone()),
                    )
                    .child(
                        Icon::new(KitIcon::ChevronRight)
                            .size(ICON_MD)
                            .ml_1()
                            .text_color(rush.text_muted),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn group_details(
        &self,
        group: Group,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rush = *cx.rush_theme();
        let app = self.app_state.read(cx);
        let mut roster = group
            .members
            .iter()
            .map(|member| {
                let agent = app.agents.iter().find(|a| a.id == member.id);
                let name = agent
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| member.id.clone());
                h_flex()
                    .items_center()
                    .h(px(INSPECTOR_ROW_HEIGHT + 6.))
                    .px(px(INSPECTOR_ROW_PAD_X))
                    .gap_2()
                    .child(render_bot_avatar(agent, &member.id, 28., cx))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .type_size(TYPE_BODY)
                            .child(name),
                    )
                    .when(member.id == group.lead, |v| {
                        v.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child("Lead"),
                        )
                    })
                    .when_some(agent, |v, a| {
                        v.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .truncate()
                                .child(format!("@{}", a.slug)),
                        )
                    })
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        roster.insert(
            0,
            h_flex()
                .items_center()
                .h(px(INSPECTOR_ROW_HEIGHT + 6.))
                .px(px(INSPECTOR_ROW_PAD_X))
                .gap_2()
                .child(Icon::new(KitIcon::User).size(ICON_TILE))
                .child(div().flex_1().type_size(TYPE_BODY).child("You"))
                .into_any_element(),
        );
        let mut links = vec![
            h_flex()
                .id("group-board")
                .items_center()
                .gap_2()
                .h(px(INSPECTOR_ROW_HEIGHT))
                .rounded(crate::theme::RADIUS_MD)
                .px_2()
                .cursor_pointer()
                .smooth()
                .hover_bg(rush.fill)
                .active_bg(rush.selection)
                .child(Icon::new(KitIcon::Columns3).size(ICON_LG))
                .child(div().flex_1().type_size(TYPE_BODY).child("Board"))
                .child(
                    Icon::new(KitIcon::ChevronRight)
                        .size(ICON_MD)
                        .text_color(rush.text_muted),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.board = true;
                    if compact {
                        this.inspector = false;
                    }
                    cx.notify();
                }))
                .into_any_element(),
        ];
        if group.space_id.as_deref() == Some(crate::models::spaces::FolderSpace::PERSONAL_ID) {
            let label = "My Space";
            links.push(
                h_flex()
                    .id("group-space")
                    .h(px(INSPECTOR_ROW_HEIGHT))
                    .items_center()
                    .gap_2()
                    .rounded(crate::theme::RADIUS_MD)
                    .px_2()
                    .cursor_pointer()
                    .smooth()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .child(Icon::new(KitIcon::Folder).size(ICON_LG))
                    .child(div().flex_1().truncate().type_size(TYPE_BODY).child(label))
                    .child(
                        Icon::new(KitIcon::ChevronRight)
                            .size(ICON_MD)
                            .text_color(rush.text_muted),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state.update(cx, |state, cx| {
                            state.navigate(NavSection::Spaces, cx);
                        });
                    }))
                    .into_any_element(),
            );
        }
        div()
            .relative()
            .h_full()
            .flex_shrink_0()
            .bg(rush.canvas)
            .when(compact, |s| s.w_full())
            .when(!compact, |s| {
                s.w(relative(0.34))
                    .min_w(px(340.))
                    .max_w(px(400.))
                    .border_l_1()
                    .border_color(rush.hair)
            })
            .child(
                v_flex()
                    .id("group-inspector")
                    .size_full()
                    .px_4()
                    .pb_4()
                    .gap_4()
                    .overflow_y_scrollbar()
                    .child(
                        window_drag(div().id("group-inspector-top"))
                            .w_full()
                            .h(px(20.))
                            .flex_shrink_0(),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .items_center()
                            .pt(px(64.))
                            .pb_1()
                            .gap_2()
                            .child(self.portraits(&group, 72., cx))
                            .child(
                                div()
                                    .type_size(TYPE_HEADLINE)
                                    .max_w_full()
                                    .truncate()
                                    .child(group.title.clone()),
                            )
                            .child(ghost_button("group-edit").label("Edit group").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.start_form(Some(group.clone()), window, cx);
                                }),
                            )),
                    )
                    .child(inspector_section(
                        "Members",
                        v_flex().w_full().children(roster),
                        rush,
                    ))
                    .child(inspector_section(
                        "Work",
                        v_flex().w_full().children(links),
                        rush,
                    )),
            )
            .child(
                div().absolute().top(px(18.)).right(px(18.)).child(
                    icon_button("group-inspector-close")
                        .icon(IconName::Close)
                        .rounded(RADIUS_PILL)
                        .bg(rush.canvas)
                        .border_1()
                        .border_color(rush.hair)
                        .tooltip("Close panel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.inspector = false;
                            cx.notify();
                        })),
                ),
            )
            .into_any_element()
    }
}
