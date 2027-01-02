//! Browse one physical directory at a time. All writes target the directory being shown.
use super::*;
use crate::models::spaces::{
    FolderContents, TreeEntry, ago, entry_detail, file_name, folder_contents, human_size,
    parent_path,
};
use crate::theme::TypeScale as _;
use crate::theme::{KeyboardStop as _, LIST_ROW_HEIGHT, RADIUS_MD, secondary_button};
use gpui::Div;

pub(super) const FOLDER_PAGE: usize = 12;
pub(super) const FILE_PAGE: usize = 50;

impl SpacesView {
    pub(super) fn reset_listing(&mut self) {
        self.folder_scroll.set_offset(Default::default());
        self.folder_limit = FOLDER_PAGE;
        self.file_limit = FILE_PAGE;
    }

    pub(super) fn browse(&mut self, path: &str, cx: &mut Context<Self>) {
        self.new_entry = None;

        self.filter = FileFilter::All;
        self.target_folder = path.to_owned();
        self.reset_listing();
        cx.notify();
    }

    /// The trail to the open folder, which is the page's title.
    pub(super) fn location(&self, folder: &str, rush: RushTheme, cx: &Context<Self>) -> AnyElement {
        if folder.is_empty() {
            let title = crate::theme::toolbar_title(div())
                .min_w_0()
                .px(px(TRAIL_PAD_X))
                .truncate()
                .text_color(rush.text)
                .child(SPACE_NAME);
            return h_flex().flex_1().min_w_0().child(title).into_any_element();
        }
        let title = open_step(file_name(folder).to_owned(), &rush)
            .px(px(TRAIL_PAD_X))
            .into_any_element();
        let entity = cx.entity().downgrade();
        h_flex()
            .flex_1()
            .min_w_0()
            .child(trail(
                parent_path(folder),
                title,
                false,
                &rush,
                move |path, window, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.library_search
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.browse(path, cx);
                    });
                },
            ))
            .into_any_element()
    }

    /// Both folder tiles and file rows use the same open, import and context menu actions.
    fn entry_surface(
        &self,
        body: Div,
        space: &FolderSpace,
        entry: &TreeEntry,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (open_id, open_path, folder) =
            (space.id.clone(), entry.path.clone(), entry.is_folder());
        let drop_id = space.id.clone();
        let drop_target = if folder {
            entry.path.as_str()
        } else {
            entry.parent()
        }
        .to_owned();
        let (id, path) = (space.id.clone(), entry.path.clone());
        let app_state = self.app_state.clone();
        let entity = cx.entity().downgrade();
        body.id(SharedString::from(format!("space-entry-{id}/{path}")))
            .keyboard_stop_on(&self.focus_handle)
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rush.focus_edge()))
            .cursor_pointer()
            .smooth()
            .hover_bg(rush.fill)
            .active_bg(rush.selection)
            .on_click(cx.listener(move |this, _, _, cx| {
                if folder {
                    this.browse(&open_path, cx);
                } else {
                    this.app_state
                        .update(cx, |state, cx| state.open_file(&open_id, &open_path, cx));
                }
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                this.import_drop(&drop_id, &drop_target, paths, window, cx);
            }))
            .context_menu(move |menu, _, _| {
                let (app_state, id, path) = (app_state.clone(), id.clone(), path.clone());
                menu.map(|menu| {
                    let (entity, id, path) = (entity.clone(), id.clone(), path.clone());
                    menu.item(MenuItem::new("Rename…").on_click(move |_, window, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.start_rename(id.clone(), path.clone(), !folder, window, cx)
                        });
                    }))
                })
                .map(|menu| {
                    let app = app_state.clone();
                    let directory = if folder {
                        path.clone()
                    } else {
                        parent_path(&path).to_owned()
                    };
                    menu.item(MenuItem::new("Show in Finder").on_click(move |_, _, cx| {
                        open_in_finder(&app, &directory, cx);
                    }))
                    .separator()
                })
                .map(|menu| {
                    menu.item(MenuItem::new("Move to Trash").on_click(move |_, _, cx| {
                        app_state.update(cx, |state, cx| {
                            state.space_delete_entry(&id, path.clone(), cx)
                        });
                    }))
                })
            })
            .into_any_element()
    }

    fn import_drop(
        &self,
        id: &str,
        parent: &str,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources = paths
            .paths()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        confirm_import(
            self.app_state.clone(),
            id.to_owned(),
            parent.to_owned(),
            sources,
            window,
            cx,
        );
    }

    /// One line per folder or file: icon and name, size or item count, and when it changed.
    #[allow(clippy::too_many_arguments)]
    fn entry_row(
        &self,
        space: &FolderSpace,
        entry: &TreeEntry,
        parent: &str,
        now: chrono::DateTime<chrono::Utc>,
        show_size: bool,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        #[cfg(target_os = "macos")]
        if entry.kind == crate::models::spaces::FileKind::Video {
            crate::models::video_media::warm_playback();
        }
        let folder = entry.is_folder();
        let name = entry.name().to_owned();
        // With a type filter, files from subfolders say which folder they are in.
        let place = filtered_subfolder_label(folder, self.filter, entry.parent(), parent);
        let size = if folder {
            entry
                .child_count
                .map(|_| entry_detail(entry))
                .unwrap_or_default()
        } else {
            match entry.size {
                Some(size) if !entry.kind.holds_frames() => human_size(size),
                _ => String::new(),
            }
        };
        let when = entry
            .modified_at
            .as_deref()
            .map(|t| ago(t, now))
            .unwrap_or_default();
        let body = h_flex()
            .w_full()
            .h(LIST_ROW_HEIGHT)
            .px(px(ROW_PAD_X))
            .gap_3()
            .items_center()
            .child(file_icon(
                if folder {
                    KitIcon::Folder
                } else {
                    kind_icon(entry.kind)
                },
                false,
                rush,
            ))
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
                            .child(name),
                    )
                    .when_some(place, |row, place| {
                        row.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(place),
                        )
                    }),
            )
            .when(show_size, |row| row.child(column(size, SIZE_WIDTH, rush)))
            .child(column(when, WHEN_WIDTH, rush));
        self.entry_surface(body, space, entry, rush, cx)
    }

    /// The inline editor for a new file or folder, or a rename, atop the list.
    fn draft_row(&self, draft: &NewEntryDraft, rush: RushTheme) -> AnyElement {
        h_flex()
            .w_full()
            .h(LIST_ROW_HEIGHT)
            .px(px(ROW_PAD_X))
            .gap_3()
            .items_center()
            .child(file_icon(
                if draft.is_file {
                    KitIcon::FileText
                } else {
                    KitIcon::Folder
                },
                false,
                rush,
            ))
            .child(
                div()
                    .w(px(280.0))
                    .child(field_control(Input::new(&draft.input), &rush)),
            )
            .child(div().flex_1())
            .child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(if draft.rename_from.is_some() {
                        "Rename"
                    } else if draft.is_file {
                        "New file"
                    } else {
                        "New folder"
                    }),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn listing(
        &self,
        space: &FolderSpace,
        parent: &str,
        contents: &FolderContents<'_>,
        truncated: bool,
        show_size: bool,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let now = chrono::Utc::now();
        let draft = self
            .new_entry
            .as_ref()
            .filter(|draft| draft.space_id == space.id && draft.parent == parent);
        let empty = contents.folders.is_empty() && contents.files.is_empty() && draft.is_none();
        if empty && !truncated {
            let title = if parent == ROOT {
                "Space is empty"
            } else {
                "This folder is empty"
            };
            let detail = if parent == ROOT {
                "Create a file or drag files here to copy them into Space."
            } else {
                ""
            };
            let actions =
                Some(
                    h_flex()
                        .gap_2()
                        .child(
                            secondary_button("spaces-empty-file")
                                .label("New File")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_new_entry(true, window, cx)
                                })),
                        )
                        .child(
                            secondary_button("spaces-empty-folder")
                                .label("New Folder")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_new_folder(window, cx)
                                })),
                        )
                        .into_any_element(),
                );
            return crate::theme::notice(title, detail, actions, &rush)
                .py_8()
                .into_any_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(draft) = draft {
            rows.push(self.draft_row(draft, rush));
        }
        rows.extend(
            contents
                .folders
                .iter()
                .take(self.folder_limit)
                .map(|folder| {
                    self.entry_row(space, folder.entry, parent, now, show_size, rush, cx)
                }),
        );
        if contents.folders.len() > self.folder_limit {
            rows.push(more_row(
                "more-folders",
                "Show more folders",
                cx.listener(|this, _, _, cx| {
                    this.folder_limit += FOLDER_PAGE;
                    cx.notify();
                }),
                rush,
            ));
        }
        rows.extend(
            contents
                .files
                .iter()
                .take(self.file_limit)
                .map(|file| self.entry_row(space, file, parent, now, show_size, rush, cx)),
        );
        if contents.files.len() > self.file_limit {
            rows.push(more_row(
                "more-files",
                "Show more files",
                cx.listener(|this, _, _, cx| {
                    this.file_limit += FILE_PAGE;
                    cx.notify();
                }),
                rush,
            ));
        }
        v_flex().w_full().children(rows).into_any_element()
    }

    /// The current folder's files.
    pub(super) fn render_folder(
        &mut self,
        space: &FolderSpace,
        padding: gpui::Pixels,
        work: f32,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app_state = self.app_state.clone();
        let spaces = &app_state.read(cx).spaces;
        let tree = spaces.trees.get(&space.id);

        let action_error = spaces.action_error.clone();
        let file_width = work - 2.0 * f32::from(padding);

        let mount_available = self.target_available(&space.id, cx);
        let mut parent = self.target_folder.clone();
        if let Some(Load::Ready(tree)) = tree {
            // When a directory disappears between refreshes, return to its closest visible ancestor.
            while !parent.is_empty()
                && !tree
                    .entries
                    .iter()
                    .any(|e| e.is_folder() && e.path == parent)
            {
                parent.truncate(parent_path(&parent).len());
                self.new_entry = None;
                self.filter = FileFilter::All;
                self.reset_listing();
            }
            self.target_folder = parent.clone();
        }
        let at_root = parent == ROOT;

        let mut tools = h_flex().flex_shrink_0().items_center().gap_2();
        let listing = match tree {
            Some(Load::Ready(tree)) => {
                let mut contents = folder_contents(&tree.entries, &parent, self.filter);
                if self.filter != FileFilter::All
                    && !contents.counts.iter().any(|(f, _)| *f == self.filter)
                {
                    self.filter = FileFilter::All;
                    contents = folder_contents(&tree.entries, &parent, self.filter);
                }
                let total = contents.counts.first().map_or(0, |(_, count)| *count);
                let can_filter = contents.counts.iter().skip(1).any(|(_, n)| *n < total)
                    || (!contents.folders.is_empty() && contents.counts.len() > 1)
                    || self.filter != FileFilter::All;
                if can_filter {
                    tools = tools.child(self.render_filter_menu(contents.counts.clone(), cx));
                }
                tools = tools.child(self.render_new_menu(cx));
                v_flex()
                    .gap_2()
                    .child(self.listing(
                        space,
                        &parent,
                        &contents,
                        tree.truncated,
                        file_width >= SIZE_COLUMN_MIN,
                        rush,
                        cx,
                    ))
                    .when(tree.truncated, |list| {
                        list.child(note(
                            "Only part of this folder could be listed.",
                            rush.text_subtle,
                        ))
                    })
                    .into_any_element()
            }
            Some(Load::Failed(TreeError::Other(err))) => {
                self.unavailable(err, &rush, cx).py_8().into_any_element()
            }
            Some(Load::Failed(TreeError::FolderMissing)) => self
                .unavailable(
                    "Space folder couldn't be found on this computer.",
                    &rush,
                    cx,
                )
                .py_8()
                .into_any_element(),
            _ if self.app_state.read(cx).awaiting_first_answer(false) => {
                super::skeleton_files(&rush, cx)
            }
            _ => crate::theme::loading_line("Reading the folder…", &rush)
                .py_2()
                .into_any_element(),
        };
        let id = space.id.clone();
        let files =
            v_flex()
                .gap(px(SECTION_GAP))
                .child(
                    h_flex()
                        .min_h(crate::theme::TOOLBAR_HEIGHT)
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().px(px(2.0)).child(
                            crate::theme::section_label(
                                if at_root { "Files" } else { "In This Folder" },
                                &rush,
                            ),
                        ))
                        .child(tools),
                )
                .child(listing);
        div()
            .id("spaces-body")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.folder_scroll)
            .when(mount_available, |body| {
                body.on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                    this.import_drop(&id, &parent, paths, window, cx);
                }))
            })
            .child(
                v_flex()
                    .px(padding)
                    .pt_2()
                    .pb(padding)
                    .gap_6()
                    .when_some(action_error, |body, err| {
                        body.child(
                            crate::theme::error_line(&err, &rush)
                                .py_2()
                                .into_any_element(),
                        )
                    })
                    .child(files),
            )
            .into_any_element()
    }
}

/// Side inset of list rows, so icons, names and labels line up down the page.
pub(super) const ROW_PAD_X: f32 = 2.0;
/// Trailing columns of a file row.
const SIZE_WIDTH: f32 = 64.0;
const WHEN_WIDTH: f32 = 64.0;
/// The files column is wide enough for the size column from this width.
const SIZE_COLUMN_MIN: f32 = 560.0;

fn filtered_subfolder_label(
    is_folder: bool,
    filter: FileFilter,
    entry_parent: &str,
    current_parent: &str,
) -> Option<String> {
    (!is_folder && filter != FileFilter::All && entry_parent != current_parent)
        .then(|| display_local_path(entry_parent))
}

/// A right-aligned trailing column of a file row.
fn column(text: String, width: f32, rush: RushTheme) -> AnyElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .justify_end()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(div().truncate().child(text))
        .into_any_element()
}

/// The last row of a long list, showing the next page.
fn more_row(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    rush: RushTheme,
) -> AnyElement {
    h_flex()
        .id(id)
        .rounded(RADIUS_MD)
        .w_full()
        .h(LIST_ROW_HEIGHT)
        .px(px(ROW_PAD_X))
        .items_center()
        .cursor_pointer()
        .smooth()
        .hover_bg(rush.fill)
        .active_bg(rush.selection)
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(label)
        .on_click(on_click)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_subfolder_label_keeps_full_parent_path() {
        assert_eq!(
            filtered_subfolder_label(false, FileFilter::Media, "Photos/2026", "Photos"),
            Some("Space/Photos/2026".into())
        );
        assert_eq!(
            filtered_subfolder_label(false, FileFilter::Media, "Photos", "Photos"),
            None
        );
        assert_eq!(
            filtered_subfolder_label(false, FileFilter::All, "Photos/2026", "Photos"),
            None
        );
        assert_eq!(
            filtered_subfolder_label(true, FileFilter::Media, "Photos/2026", "Photos"),
            None
        );
    }
}
