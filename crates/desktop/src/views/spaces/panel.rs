//! Active bots stack below the files in narrow windows.

use super::*;
use crate::theme::TypeScale as _;

use crate::views::inspector_box::{INSPECTOR_ROW_PAD_X, box_row_corners, inspector_section};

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
            // 13px puts the first label on the files column's first label line.
            .child(v_flex().w_full().px_4().pt(px(13.0)).pb_4().child(section))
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
        let last = presence.len() - 1;
        let rows = presence.into_iter().enumerate().map(|(ix, p)| {
            let agent = agents.iter().find(|a| a.id == p.bot_id);
            let name = agent
                .map(|a| a.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| {
                    if p.bot_name.is_empty() {
                        p.bot_id.clone()
                    } else {
                        p.bot_name.clone()
                    }
                });
            let space_id = space.id.clone();
            let path = p
                .path
                .clone()
                .filter(|path| !missing && path.starts_with("@local/"));
            box_row_corners(
                h_flex()
                    .id(SharedString::from(format!("space-presence-{ix}")))
                    .w_full()
                    .h(px(PANEL_ROW_HEIGHT))
                    .px(px(INSPECTOR_ROW_PAD_X))
                    .gap_2p5()
                    .items_center()
                    .when(path.is_some(), |s| {
                        s.cursor_pointer().hover(|s| s.bg(rush.fill))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(path) = &path {
                            this.app_state.update(cx, |state, cx| {
                                state.open_file_window(&space_id, path, cx)
                            });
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
                    ),
                ix == 0,
                ix == last,
            )
            .into_any_element()
        });
        Some(inspector_section(
            "Working now",
            crate::theme::grouped_list(rows, &rush),
            rush,
        ))
    }
}
