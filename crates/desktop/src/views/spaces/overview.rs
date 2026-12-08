use super::*;
use crate::models::spaces::{SpaceTree, TreeEntry, ago};
use crate::theme::TYPE_HEADLINE;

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
            .px(padding).pt_4().pb(padding).gap_6()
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
                    .child(primary_button("overview-first-folder")
                        .icon(Icon::new(KitIcon::Plus).size(px(14.0))).label("New Space")
                        .on_click(cx.listener(|this, _, window, cx| this.start_new_space(window, cx))))
                    .child(secondary_button("overview-link-folder").label("Link existing folder")
                        .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx)))),
            ))
            .when_some(self.new_space.as_ref(), |body, input| body.child(
                h_flex().gap_2().items_center()
                    .child(div().w(px(240.0)).child(field_control(Input::new(input))))
                    .child(secondary_button("create-space-confirm").label("Create Space").on_click(cx.listener(|this, _, _, cx| this.commit_new_space(cx))))
                    .child(secondary_button("create-space-cancel").label("Cancel").on_click(cx.listener(|this, _, _, cx| { this.new_space = None; this.new_space_subscription = None; cx.notify(); })))
            ))
            .when(has_spaces && self.new_space.is_none(), |body| body.child(
                div().child(secondary_button("overview-link-existing").label("Link existing folder")
                    .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx)))) ))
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
                    v_flex().gap_3()
                        .child(section_heading(if searching { "Matching spaces" } else { "Your spaces" }, rush))
                        .child(h_flex().gap_3().flex_wrap().children(folders.into_iter().map(|space|
                            self.overview_folder(space, spaces.trees.get(&space.id), rush, cx)))),
                ))
                .when(!files.is_empty(), |body| body.child(
                    v_flex().gap_2()
                        .child(section_heading(if searching { "Matching files" } else { "Recently modified" }, rush))
                        .children(files.into_iter().map(|(s, f)| self.overview_file(s, f, now, rush, cx)))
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
        v_flex()
            .size_full()
            .child(
                div().flex_shrink_0().px(padding).pt(padding).child(
                    div()
                        .w_full()
                        .max_w(px(220.0))
                        .child(field_control(Input::new(&self.search)).cleanable(true)),
                ),
            )
            .child(
                div()
                    .id("spaces-overview")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.overview_scroll)
                    .child(content),
            )
            .into_any_element()
    }

    fn overview_folder(
        &self,
        space: &FolderSpace,
        tree: Option<&Load<SpaceTree, TreeError>>,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut preview = Vec::new();
        let status = match tree {
            Some(Load::Ready(tree)) => {
                let count = tree
                    .entries
                    .iter()
                    .filter(|entry| !entry.is_folder())
                    .count();
                let direct = || {
                    tree.entries
                        .iter()
                        .filter(|entry| entry.parent().is_empty())
                };
                preview.extend(
                    direct()
                        .filter(|entry| entry.is_folder())
                        .chain(direct().filter(|entry| !entry.is_folder()))
                        .take(3)
                        .map(TreeEntry::name),
                );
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
        v_flex()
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
            .gap_3()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .cursor_pointer()
            .hover(|s| s.bg(rush.item_raised))
            .on_click(cx.listener(move |this, _, _, cx| this.open_space(&id, cx)))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(KitIcon::Folder)
                            .size(px(22.0))
                            .text_color(rush.icon),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(status),
                    ),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(TYPE_HEADLINE)
                            .child(space.name.clone()),
                    )
                    .when(!preview.is_empty(), |tile| {
                        tile.child(
                            div()
                                .truncate()
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.text_muted)
                                .child(preview.join(" · ")),
                        )
                    })
                    .when(!space.managed, |tile| {
                        tile.child(
                            div()
                                .truncate()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(tilde(&space.path)),
                        )
                    }),
            )
            .into_any_element()
    }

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
            format!("{} / {}", space.name, file.parent())
        };
        let location = match file
            .last_editor
            .as_deref()
            .map(str::trim)
            .filter(|editor| !editor.is_empty())
        {
            Some(editor) => format!("{location} · {editor}"),
            None => location,
        };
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
            .h(px(48.0))
            .px_2()
            .gap_3()
            .items_center()
            .rounded(RADIUS_SM)
            .cursor_pointer()
            .hover(|s| s.bg(rush.fill))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.app_state
                    .update(cx, |state, cx| state.open_file_window(&space_id, &path, cx));
            }))
            .child(
                Icon::new(kind_icon(file.kind))
                    .size(px(17.0))
                    .text_color(rush.icon),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .child(file.name().to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(location),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(modified),
            )
            .into_any_element()
    }
}
