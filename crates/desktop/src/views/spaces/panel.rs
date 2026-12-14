//! Active bots and their Results stack below the files in narrow windows.

use gpui_component::tooltip::Tooltip;

use super::*;
use crate::models::spaces::ago;
use crate::theme::TypeScale as _;

use crate::views::inspector_box::{INSPECTOR_ROW_PAD_X, box_row_corners, inspector_section};

/// The panel docks beside the files once the page (beside the app sidebar) is this wide;
/// narrower, it stacks below them.
pub(super) const PANEL_DOCK_MIN: f32 = 860.0;
pub(super) const PANEL_WIDTH: f32 = 300.0;
const PANEL_ROW_HEIGHT: f32 = 36.0;
/// Results shown before "Show all".
const RESULTS_PREVIEW: usize = 5;

impl SpacesView {
    /// The panel's sections, in reading order; empty when nothing is worth showing.
    pub(super) fn panel_sections(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let query = self.library_search.read(cx).value().to_lowercase();
        [
            self.render_presence(space, rush, cx)
                .map(|body| inspector_section("Working now", body, rush)),
            self.render_results(space, &query, rush, cx)
                .map(|body| inspector_section("Results", body, rush)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The docked panel beside the files.
    pub(super) fn render_panel(&self, sections: Vec<AnyElement>, rush: RushTheme) -> AnyElement {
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
            .child(
                v_flex()
                    .w_full()
                    .px_4()
                    .pt(px(13.0))
                    .pb_4()
                    .gap_5()
                    .children(sections),
            )
            .into_any_element()
    }

    /// Bots at work in the Space now, each opening the file it works in.
    fn render_presence(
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
        Some(crate::theme::grouped_list(rows, &rush).into_any_element())
    }

    /// What bots delivered in this Space, newest first. `None` while loading or when there is
    /// nothing (or nothing matching `query`).
    pub(super) fn render_results(
        &self,
        space: &FolderSpace,
        query: &str,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let now = chrono::Utc::now();
        let state = self.app_state.read(cx);
        let missing = state.spaces.tree_folder_missing(&space.id);
        let items: Vec<SpaceResult> = match state.spaces.results.get(&space.id)? {
            Load::Ready(items) => items
                .iter()
                .filter(|item| query.is_empty() || result_text(item).contains(query))
                .cloned()
                .collect(),
            Load::Failed(err) => return Some(note(err, rush.danger)),
            _ => return None,
        };
        if items.is_empty() {
            return None;
        }
        let total = items.len();
        let shown = if self.results_expanded || !query.is_empty() {
            total
        } else {
            total.min(RESULTS_PREVIEW)
        };
        let more = total - shown;
        let toggle = query.is_empty() && total > RESULTS_PREVIEW;
        let last = shown - 1;
        let mut rows: Vec<AnyElement> = items
            .into_iter()
            .take(shown)
            .enumerate()
            .map(|(ix, item)| {
                let delivered = item.source_id.is_some() || item.manifest.is_some();
                let summary = if item.summary.is_empty() {
                    item.path
                        .as_deref()
                        .map(display_local_path)
                        .or(item.conversation_title.clone())
                        .unwrap_or_else(|| item.kind.label().to_owned())
                } else {
                    item.summary.clone()
                };
                let detail = match item.bot_name.as_deref().filter(|n| !n.is_empty()) {
                    Some(who) => format!("{who}: {summary}"),
                    None => summary,
                };
                let when = ago(&item.created_at, now);
                let space_id = space.id.clone();
                let working_space_id = space_id.clone();
                let app_state = self.app_state.clone();
                let title = item.title.clone();
                let viewer_title = title.clone();
                let path = item
                    .path
                    .clone()
                    .filter(|path| !missing && path.starts_with("@local/"));
                let working_path = path.clone();
                let source = item
                    .source_id
                    .clone()
                    .or_else(|| {
                        item.manifest
                            .as_ref()
                            .filter(|files| files.len() == 1)
                            .map(|files| files[0].source_id.clone())
                    })
                    .map(|id| format!("rushdino://source/{id}"));
                let project = item.manifest.clone().filter(|files| files.len() != 1);
                let url = item
                    .url
                    .clone()
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://"));
                let opens =
                    source.is_some() || project.is_some() || path.is_some() || url.is_some();
                let hint = if delivered {
                    "Opens the delivered version"
                } else if path.is_some() {
                    "Opens the working file"
                } else {
                    "Opens the result"
                };
                box_row_corners(
                    h_flex()
                        .id(SharedString::from(format!("space-result-{ix}")))
                        .w_full()
                        .px(px(INSPECTOR_ROW_PAD_X))
                        .py_2()
                        .gap_2p5()
                        .items_start()
                        .when(opens, |s| {
                            s.cursor_pointer()
                                .hover(|s| s.bg(rush.fill))
                                .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(source) = &source {
                                crate::views::links::open_message_link(source, cx);
                            } else if let Some(files) = &project {
                                crate::views::revision_view::open_project(
                                    viewer_title.clone(),
                                    files.clone(),
                                    cx,
                                );
                            } else if let Some(path) = &path {
                                this.app_state.update(cx, |state, cx| {
                                    state.open_file_window(&space_id, path, cx)
                                });
                            } else if let Some(url) = &url {
                                let _ = open::that(url);
                            }
                        }))
                        .context_menu(move |menu, _, _| {
                            let path = working_path.clone();
                            let space_id = working_space_id.clone();
                            let app_state = app_state.clone();
                            menu.when_some(path, |menu, path| {
                                menu.item(PopupMenuItem::new("Open working file").on_click(
                                    move |_, _, cx| {
                                        app_state.update(cx, |state, cx| {
                                            state.open_file_window(&space_id, &path, cx)
                                        });
                                    },
                                ))
                            })
                        })
                        .child(file_icon(kind_icon(item.kind), false, rush))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .type_size(TYPE_SECONDARY)
                                                .text_color(rush.text)
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_subtle)
                                                .child(when),
                                        ),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_subtle)
                                        .child(detail),
                                ),
                        ),
                    ix == 0,
                    ix == last && !toggle,
                )
                .into_any_element()
            })
            .collect();
        if toggle {
            rows.push(
                box_row_corners(
                    h_flex()
                        .id("space-results-more")
                        .w_full()
                        .h(px(PANEL_ROW_HEIGHT))
                        .px(px(INSPECTOR_ROW_PAD_X))
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(rush.fill))
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(if more > 0 {
                            format!("Show {more} more")
                        } else {
                            "Show fewer".to_owned()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.results_expanded = !this.results_expanded;
                            cx.notify();
                        })),
                    false,
                    true,
                )
                .into_any_element(),
            );
        }
        Some(crate::theme::grouped_list(rows, &rush).into_any_element())
    }
}

/// Everything a result can be found by in the Library search, lowercased.
fn result_text(item: &SpaceResult) -> String {
    format!(
        "{} {} {} {} {} {}",
        item.title,
        item.summary,
        item.path.as_deref().unwrap_or_default(),
        item.bot_name.as_deref().unwrap_or_default(),
        item.conversation_title.as_deref().unwrap_or_default(),
        item.manifest
            .as_ref()
            .map(|files| files
                .iter()
                .map(|file| format!("{} {}", file.path, file.source_id))
                .collect::<Vec<_>>()
                .join(" "))
            .unwrap_or_default()
    )
    .to_lowercase()
}
