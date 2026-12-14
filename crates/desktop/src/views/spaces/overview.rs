use super::*;
use crate::models::spaces::{SpaceTree, TreeEntry, ago};
use crate::theme::TYPE_HEADLINE;
use crate::theme::TypeScale as _;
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
        let content = v_flex()
            .w_full().max_w(px(1000.0))
            .px(padding).pt_2().pb(padding).gap_6()
            .when_some(spaces.action_error.clone(), |body, err| body.child(crate::theme::error_line(&err, &rush).py_2().into_any_element()))
            .when_some(spaces.list_error.clone(), |body, err| body.child(
                crate::theme::section_error(
                    &crate::theme::plain_reason(&err),
                    crate::theme::retry_button("overview-retry").on_click(cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |state, cx| state.refresh_spaces(cx));
                    })),
                    &rush,
                ),
            ))
            .when(!spaces.loaded && !has_spaces && spaces.list_error.is_none(), |body| {
                body.child(crate::theme::loading_line("Reading your files…", &rush).py_2().into_any_element())
            })
            .when(first_space && !self.opening_home, |body| body.child(
                crate::theme::notice(
                    "My Space is empty",
                    "Use + New to create a folder or document, upload files, or link an existing folder.",
                    None,
                    &rush,
                )
                .py_8(),
            ))
            .when(self.opening_home, |body| body.child(crate::theme::loading_line("Opening My Space…", &rush).py_2().into_any_element()))
            .child(self.overview_sections(rush, cx));
        div()
            .id("spaces-overview")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.overview_scroll)
            .child(content)
            .into_any_element()
    }

    pub(super) fn overview_sections(&self, rush: RushTheme, cx: &Context<Self>) -> AnyElement {
        let spaces = &self.app_state.read(cx).spaces;
        let query = self.search.read(cx).value();
        v_flex()
            .gap_6()
            .when(!spaces.list.is_empty(), |body| {
                let searching = !query.trim().is_empty();
                let (mut folders, files, more, partial) = if searching {
                    let found = spaces.search(&query, self.search_limit);
                    let more = found.file_count > found.files.len();
                    (found.spaces, found.files, more, found.partial)
                } else {
                    (
                        spaces.list.iter().collect(),
                        spaces.latest_files(RECENT_LIMIT),
                        false,
                        false,
                    )
                };
                folders.retain(|space| !space.is_personal());
                let empty = files.is_empty() && folders.is_empty();
                let now = chrono::Utc::now();
                body.when(!folders.is_empty(), |body| {
                    body.child(
                        v_flex()
                            .gap(px(SECTION_GAP))
                            .child(
                                crate::theme::section_label(
                                    if searching {
                                        "Matching folders"
                                    } else {
                                        "Other folders"
                                    },
                                    &rush,
                                )
                                .px(px(2.0)),
                            )
                            .child(
                                h_flex()
                                    .gap_3()
                                    .flex_wrap()
                                    .children(folders.into_iter().map(|space| {
                                        self.overview_folder(
                                            space,
                                            spaces.trees.get(&space.id),
                                            rush,
                                            cx,
                                        )
                                    })),
                            ),
                    )
                })
                .when(!files.is_empty(), |body| {
                    body.child(
                        v_flex()
                            .gap(px(SECTION_GAP))
                            .child(
                                crate::theme::section_label(
                                    if searching {
                                        "Matching files"
                                    } else {
                                        "Recently changed"
                                    },
                                    &rush,
                                )
                                .px(px(2.0)),
                            )
                            .child(crate::theme::grouped_list(
                                files
                                    .into_iter()
                                    .map(|(s, f)| self.overview_file(s, f, now, rush, cx)),
                                &rush,
                            ))
                            .when(more, |list| {
                                list.child(
                                    div().child(
                                        secondary_button("spaces-more-files")
                                            .label("Show more files")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.search_limit = this
                                                    .search_limit
                                                    .saturating_add(SEARCH_PAGE_SIZE);
                                                cx.notify();
                                            })),
                                    ),
                                )
                            }),
                    )
                })
                .when(empty && searching, |body| {
                    body.child(note(
                        if partial {
                            "No matches in the available folders and files."
                        } else {
                            "No matching folders or files."
                        },
                        rush.text_muted,
                    ))
                })
                .when(partial, |body| {
                    body.child(note(
                        "Some folder listings are incomplete or unavailable.",
                        rush.text_subtle,
                    ))
                })
            })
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
        let state = self.app_state.read(cx);
        let active = state
            .spaces
            .presence
            .get(&space.id)
            .is_some_and(|p| !p.is_empty());
        let remove_id = space.id.clone();
        let space_name = space.name.clone();
        let folder = space.path.clone();
        let missing = state.spaces.tree_folder_missing(&space.id);
        let managed = space.managed;
        // A Space on a server elsewhere has no folder on this computer to show.
        let remote = state.server_is_remote();
        let app_state = self.app_state.clone();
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
                    .size(crate::theme::ICON_LG)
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
                            .type_size(TYPE_HEADLINE)
                            .child(space.name.clone()),
                    )
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(status),
                    ),
            )
            .when(active, |s| {
                s.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent))
            })
            .context_menu(move |menu, _, _| {
                let folder = folder.clone();
                let app_state = app_state.clone();
                let remove_id = remove_id.clone();
                let name = space_name.clone();
                menu.when(!missing && !managed && !remote, |menu| {
                    menu.item(
                        PopupMenuItem::new("Show in Finder").on_click(move |_, _, _| {
                            let _ = open::that(&folder);
                        }),
                    )
                    .separator()
                })
                .item(
                    PopupMenuItem::new("Remove from RushDino").on_click(move |_, window, cx| {
                        confirm_remove_space(
                            app_state.clone(),
                            remove_id.clone(),
                            &name,
                            managed,
                            window,
                            cx,
                        );
                    }),
                )
            })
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
                            .type_size(TYPE_BODY)
                            .text_color(rush.text)
                            .child(file.name().to_owned()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(location),
                    ),
            )
            .child(
                div()
                    .w(px(120.0))
                    .flex_shrink_0()
                    .truncate()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(editor),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(modified),
            )
            .into_any_element()
    }
}
