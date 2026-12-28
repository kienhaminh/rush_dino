//! Active bots stack below the files in narrow windows.

use super::*;
use crate::theme::TypeScale as _;

use crate::views::inspector_box::inspector_section;

/// The panel docks beside the files once the page (beside the app sidebar) is this wide;
/// narrower, it stacks below them.
pub(super) const PANEL_DOCK_MIN: f32 = 860.0;
pub(super) const PANEL_WIDTH: f32 = 300.0;
const PANEL_ROW_HEIGHT: f32 = 36.0;

impl SpacesView {
    /// The docked panel beside the files.
    pub(super) fn render_panel(&self, section: AnyElement, rush: RushTheme) -> AnyElement {
        div()
            .id("space-panel")
            .w(px(PANEL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(rush.hair)
            .overflow_y_scroll()
            .track_scroll(&self.panel_scroll)
            // Match the top padding and centre line of the Files toolbar.
            .child(
                v_flex()
                    .w_full()
                    .px_4()
                    .pt(px(8.)
                        + (crate::theme::TOOLBAR_HEIGHT
                            - crate::theme::line_height(TYPE_SECONDARY))
                            / 2.)
                    .pb_4()
                    .child(section),
            )
            .into_any_element()
    }

    /// Bots at work in the Space now, each opening the file it works in.
    pub(super) fn render_presence(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        let presence = state.spaces.presence.get(&space.id)?.clone();
        if presence.is_empty() {
            return None;
        }
        let missing = state.spaces.tree_folder_missing(&space.id);
        let agents = state.agents.clone();
        let rows = presence.into_iter().enumerate().map(|(ix, p)| {
            let agent = agents.iter().find(|a| a.id == p.bot_id);
            let name = agent
                .map(|a| a.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| {
                    if p.bot_name.is_empty() {
                        crate::models::fallback_bot_label(&p.bot_id).to_owned()
                    } else {
                        p.bot_name.clone()
                    }
                });
            let space_id = space.id.clone();
            let path = p.path.clone().filter(|path| !missing && !path.is_empty());
            h_flex()
                .id(SharedString::from(format!("space-presence-{ix}")))
                .w_full()
                .h(px(PANEL_ROW_HEIGHT))
                .rounded(crate::theme::RADIUS_MD)
                .px_2()
                .gap_2p5()
                .items_center()
                .smooth()
                .when(path.is_some(), |s| {
                    s.cursor_pointer()
                        .hover_bg(rush.fill)
                        .active_bg(rush.selection)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &path {
                        this.app_state
                            .update(cx, |state, cx| state.open_file(&space_id, path, cx));
                    }
                }))
                .child(render_bot_avatar(agent, &p.bot_id, 22.0, cx))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(120.0))
                        .truncate()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(if p.path.is_some() {
                            rush.accent_text
                        } else {
                            rush.text_subtle
                        })
                        .child(presence_line(&p)),
                )
                .into_any_element()
        });
        Some(inspector_section(
            "Working Now",
            v_flex().w_full().children(rows),
            rush,
        ))
    }
}
