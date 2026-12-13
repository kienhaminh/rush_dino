use super::*;
use crate::models::spaces::{SpaceTree, TreeEntry, ago};
use crate::theme::TYPE_HEADLINE;
use gpui_component::tooltip::Tooltip;

const RECENT_LIMIT: usize = 6;

impl SpacesView {
    pub(super) fn render_overview(
        &self,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spaces = &self.app_state.read(cx).spaces;
        let has_spaces = !spaces.list.is_empty();
        let first_space = spaces.loaded && !has_spaces && spaces.list_error.is_none();
        let query = self.search.read(cx).value();
        let content = v_flex()
            .w_full().max_w(px(1000.0))
            .px(padding).pt_2().pb(padding).gap_6()
            .when_some(spaces.action_error.clone(), |body, err| body.child(note(&err, rush.danger)))
            .when_some(spaces.list_error.clone(), |body, err| body.child(
                v_flex().items_start().gap_1()
                    .child(note(&err, rush.danger))
                    .child(secondary_button("overview-retry").label("Retry").on_click(cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |state, cx| state.refresh_spaces(cx));
                    }))),
            ))
            .when(!spaces.loaded && !has_spaces && spaces.list_error.is_none(), |body| {
                body.child(note("Reading your spaces…", rush.text_subtle))
            })
            .when(first_space && self.new_space.is_none(), |body| body.child(
                v_flex().items_start().gap_3().p_6().bg(rush.item).rounded(RADIUS_LG)
                    .child(Icon::new(KitIcon::FolderOpen).size(px(28.0)).text_color(rush.icon))
                    .child(crate::theme::page_title(div()).child("Create your first Space"))
                    .child(div().max_w(px(440.0)).text_size(TYPE_BODY).text_color(rush.text_muted)
                        .child("Create a Space for a project, a class, or anything you're working on. Your bots can read and write its files."))
                    .child(h_flex().gap_2()
                        .child(primary_button("overview-first-folder")
                            .icon(Icon::new(KitIcon::Plus).size(px(14.0))).label("New Space")
                            .on_click(cx.listener(|this, _, window, cx| this.start_new_space(window, cx))))
                        .child(secondary_button("overview-link-folder")
                            .icon(Icon::new(KitIcon::FolderSymlink).size(px(14.0))).label("Link existing folder")
                            .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx))))),
            ))
            .when_some(self.new_space.as_ref(), |body, input| body.child(
                h_flex().gap_2().items_center()
                    .child(div().w(px(240.0)).child(crate::theme::field_control_sm(Input::new(input))))
                    .child(secondary_button("create-space-confirm").label("Create Space").on_click(cx.listener(|this, _, _, cx| this.commit_new_space(cx))))
                    .child(secondary_button("create-space-cancel").label("Cancel").on_click(cx.listener(|this, _, _, cx| { this.new_space = None; this.new_space_subscription = None; cx.notify(); })))
            ))
            .when(has_spaces, |body| {
                let searching = !query.trim().is_empty();
                let (folders, files, more, partial) = if searching {
                    let found = spaces.search(&query, self.search_limit);
                    let more = found.file_count > found.files.len();
                    (found.spaces, found.files, more, found.partial)
                } else {
                    (spaces.list.iter().collect(), spaces.latest_files(RECENT_LIMIT), false, false)
                };
                let empty = files.is_empty() && folders.is_empty();
                let now = chrono::Utc::now();
                body.when(!folders.is_empty(), |body| body.child(
                    v_flex().gap(px(SECTION_GAP))
                        .child(crate::theme::section_label(if searching { "Matching spaces" } else { "Your spaces" }, &rush).px(px(2.0)))
                        .child(h_flex().gap_3().flex_wrap().children(folders.into_iter().map(|space|
                            self.overview_folder(space, spaces.trees.get(&space.id), rush, cx)))),
                ))
                .when(!files.is_empty(), |body| body.child(
                    v_flex().gap(px(SECTION_GAP))
                        .child(crate::theme::section_label(if searching { "Matching files" } else { "Recently changed" }, &rush).px(px(2.0)))
                        .child(crate::theme::grouped_list(files.into_iter().map(|(s, f)| self.overview_file(s, f, now, rush, cx)), &rush))
                        .when(more, |list| list.child(
                            div().child(secondary_button("spaces-more-files").label("Show more files")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.search_limit = this.search_limit.saturating_add(SEARCH_PAGE_SIZE);
                                    cx.notify();
                                }))),
                        )),
                ))
                .when(empty, |body| body.child(note(
                    if partial { "No matches in the available spaces and files." } else { "No matching spaces or files." },
                    rush.text_muted,
                )))
                .when(partial, |body| body.child(note("Some space listings are incomplete or unavailable.", rush.text_subtle)))
            });
        div()
            .id("spaces-overview")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.overview_scroll)
            .child(content)
            .into_any_element()
    }

    fn overview_folder(
        &self,
        space: &FolderSpace,
        tree: Option<&Load<SpaceTree, TreeError>>,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let status = match tree {
            Some(Load::Ready(tree)) => {
                let count = tree
                    .entries
                    .iter()
                    .filter(|entry| !entry.is_folder())
                    .count();
                if tree.truncated {
                    format!("{count} files listed")
                } else if count == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{count} files")
                }
            }
            Some(Load::Failed(TreeError::FolderMissing)) if !space.managed => {
                "Folder not found".to_owned()
            }
            Some(Load::Failed(TreeError::FolderMissing)) => "Files unavailable".to_owned(),
            Some(Load::Failed(TreeError::Other(_))) => "Couldn’t load files".to_owned(),
            _ => "Loading files…".to_owned(),
        };
        let id = space.id.clone();
        h_flex()
            .id(SharedString::from(format!("overview-folder-{id}")))
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rush.accent))
            .flex_1()
            .flex_basis(px(220.0))
            .max_w(px(310.0))
            .min_w_0()
            .p_4()
            .items_center()
            .gap_2()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .cursor_pointer()
            .hover(|s| s.bg(rush.item_raised))
            .on_click(cx.listener(move |this, _, _, cx| this.open_space(&id, cx)))
            .when(!space.managed, |tile| {
                let path = tilde(&space.path);
                tile.tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
            })
            .child(
                Icon::new(KitIcon::Folder)
                    .size(px(18.0))
                    .text_color(rush.icon),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(TYPE_HEADLINE)
                            .child(space.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(status),
                    ),
            )
            .into_any_element()
    }

    /// A recently changed file: one line with where it lives, who changed it and when.
    fn overview_file(
        &self,
        space: &FolderSpace,
        file: &TreeEntry,
        now: chrono::DateTime<chrono::Utc>,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (space_id, path) = (space.id.clone(), file.path.clone());
        let location = if file.parent().is_empty() {
            space.name.clone()
        } else {
            format!("{} / {}", space.name, display_local_path(file.parent()))
        };
        let editor = file
            .last_editor
            .as_deref()
            .map(str::trim)
            .filter(|editor| !editor.is_empty())
            .unwrap_or_default()
            .to_owned();
        let modified = file
            .modified_at
            .as_deref()
            .map(|t| ago(t, now))
            .unwrap_or_default();
        h_flex()
            .id(SharedString::from(format!(
                "overview-file-{space_id}/{path}"
            )))
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rush.accent))
            .w_full()
            .h(crate::theme::LIST_ROW_HEIGHT)
            .px(px(14.0))
            .gap_3()
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(rush.item_raised))
            .on_click(cx.listener(move |this, _, _, cx| {
                if path.starts_with("@local/") {
                    let available = this
                        .app_state
                        .read(cx)
                        .spaces
                        .trees
                        .get(&space_id)
                        .and_then(Load::ready)
                        .and_then(|tree| tree.entries.iter().find(|entry| entry.path == "@local"))
                        .is_some_and(|entry| {
                            entry.device_name.is_none()
                                || (entry.local_available && !entry.needs_relink)
                        });
                    if !available {
                        return;
                    }
                }
                this.app_state
                    .update(cx, |state, cx| state.open_file_window(&space_id, &path, cx));
            }))
            .child(file_icon(kind_icon(file.kind), false, rush))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .text_color(rush.text)
                            .child(file.name().to_owned()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(location),
                    ),
            )
            .child(
                div()
                    .w(px(120.0))
                    .flex_shrink_0()
                    .truncate()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(editor),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(modified),
            )
            .into_any_element()
    }
}
