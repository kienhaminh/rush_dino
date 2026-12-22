//! Browse one physical directory at a time. All writes target the directory being shown.
use super::*;
use crate::models::spaces::{
    FolderContents, TreeEntry, ago, entry_detail, file_name, folder_contents, human_size,
    parent_path,
};
use crate::theme::TypeScale as _;
use crate::theme::{KeyboardStop as _, LIST_ROW_HEIGHT, RADIUS_MD, ghost_button, secondary_button};
use gpui::Div;

pub(super) const FOLDER_PAGE: usize = 12;
pub(super) const FILE_PAGE: usize = 50;

fn ancestors(parent: &str) -> Vec<(&str, &str)> {
    let mut route = Vec::new();
    let mut path = parent;
    while !path.is_empty() {
        route.push((path, file_name(path)));
        path = parent_path(path);
    }
    route.reverse();
    route
}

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

    pub(super) fn location(&self, parent: &str, rush: RushTheme, cx: &Context<Self>) -> AnyElement {
        let route = ancestors(parent);
        // The open folder is the page's title; the ones above it lead back up.
        let here = |name: &str| {
            crate::theme::toolbar_title(div())
                .min_w_0()
                .px(px(TRAIL_PAD_X))
                .truncate()
                .text_color(rush.text)
                .child(name.to_owned())
        };
        let mut trail = h_flex()
            .min_w_0()
            .flex_1()
            .items_center()
            .gap_0p5()
            .map(|trail| {
                if route.is_empty() {
                    return trail.child(here(MY_SPACE));
                }
                trail.child(
                    ghost_button("spaces-back")
                        .px(px(TRAIL_PAD_X))
                        .label(MY_SPACE)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.library_search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            this.browse(ROOT, cx);
                        })),
                )
            });
        for (index, &(path, name)) in route.iter().enumerate() {
            if route.len() > 4 && index > 1 && index < route.len() - 2 {
                continue;
            }
            trail = trail.child(
                Icon::new(IconName::ChevronRight)
                    .size(crate::theme::ICON_SM)
                    .flex_shrink_0()
                    .text_color(rush.text_subtle),
            );
            if index + 1 == route.len() {
                trail = trail.child(here(name));
            } else if route.len() > 4 && index == 1 {
                let ancestors: Vec<_> = route[1..route.len() - 2]
                    .iter()
                    .map(|(path, name)| (path.to_string(), name.to_string()))
                    .collect();
                let entity = cx.entity().downgrade();
                trail = trail.child(
                    action_icon("spaces-ancestors", KitIcon::Ellipsis, "Parent folders")
                        .dropdown_menu(move |menu, _, _| {
                            ancestors.iter().fold(menu, |menu, (path, name)| {
                                let (entity, path) = (entity.clone(), path.clone());
                                menu.item(PopupMenuItem::new(name.clone()).on_click(
                                    move |_, _, cx| {
                                        let _ =
                                            entity.update(cx, |this, cx| this.browse(&path, cx));
                                    },
                                ))
                            })
                        }),
                );
            } else {
                let path = path.to_owned();
                trail = trail.child(
                    ghost_button(("spaces-ancestor", index))
                        .px(px(TRAIL_PAD_X))
                        .max_w(px(136.0))
                        .min_w_0()
                        .child(div().min_w_0().truncate().child(name.to_owned()))
                        .on_click(cx.listener(move |this, _, _, cx| this.browse(&path, cx))),
                );
            }
        }
        trail.into_any_element()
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
                    this.app_state.update(cx, |state, cx| {
                        state.open_file_window(&open_id, &open_path, cx)
                    });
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
                    menu.item(
                        PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.start_rename(id.clone(), path.clone(), !folder, window, cx)
                            });
                        }),
                    )
                })
                .map(|menu| {
                    let app = app_state.clone();
                    let directory = if folder {
                        path.clone()
                    } else {
                        parent_path(&path).to_owned()
                    };
                    menu.item(
                        PopupMenuItem::new("Show in Finder").on_click(move |_, _, cx| {
                            open_in_finder(&app, &directory, cx);
                        }),
                    )
                    .separator()
                })
                .map(|menu| {
                    menu.item(
                        PopupMenuItem::new("Move to trash").on_click(move |_, _, cx| {
                            app_state.update(cx, |state, cx| {
                                state.space_delete_entry(&id, path.clone(), cx)
                            });
                        }),
                    )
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

    /// One line per folder or file: icon and name, then who changed it last (or the bot
    /// at work in it now), its size or item count, and when it changed.
    #[allow(clippy::too_many_arguments)]
    fn entry_row(
        &self,
        space: &FolderSpace,
        entry: &TreeEntry,
        parent: &str,
        working: Option<&SpacePresence>,
        now: chrono::DateTime<chrono::Utc>,
        columns: Columns,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let folder = entry.is_folder();
        let name = entry.name().to_owned();
        // With a type filter, files from subfolders say which folder they are in.
        let place =
            (!folder && self.filter != FileFilter::All && entry.parent() != parent).then(|| {
                let folder = entry
                    .parent()
                    .strip_prefix(parent)
                    .unwrap_or(entry.parent())
                    .trim_start_matches('/');
                display_local_path(folder)
            });
        let size = if folder {
            entry
                .child_count
                .map(|_| entry_detail(entry))
                .unwrap_or_default()
        } else {
            match entry.size {
                Some(size) if entry.kind != crate::models::spaces::FileKind::Canvas => {
                    human_size(size)
                }
                _ => String::new(),
            }
        };
        let when = entry
            .modified_at
            .as_deref()
            .map(|t| ago(t, now))
            .unwrap_or_default();
        let who = match working {
            Some(p) => Some(
                h_flex()
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(6.0))
                            .rounded(RADIUS_PILL)
                            .bg(rush.accent),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rush.accent_text)
                            .child(format!(
                                "{} is {}",
                                if p.bot_name.is_empty() {
                                    &p.bot_id
                                } else {
                                    &p.bot_name
                                },
                                working_verb(entry.kind)
                            )),
                    )
                    .into_any_element(),
            ),
            None if columns.who => Some(
                div()
                    .truncate()
                    .text_color(rush.text_subtle)
                    .child(entry.last_editor.clone().unwrap_or_default())
                    .into_any_element(),
            ),
            None => None,
        };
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
                                .flex_shrink_0()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(place),
                        )
                    }),
            )
            .when_some(who, |row, who| {
                row.child(
                    div()
                        .w(px(WHO_WIDTH))
                        .flex_shrink_0()
                        .min_w_0()
                        .type_size(TYPE_MICRO)
                        .child(who),
                )
            })
            .when(columns.size, |row| {
                row.child(column(size, SIZE_WIDTH, rush))
            })
            .child(column(when, WHEN_WIDTH, rush));
        self.entry_surface(body, space, entry, rush, cx)
    }

    /// The inline editor for a new file, folder or Knowledge page, or a rename, atop the list.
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
                    .child(field_control(Input::new(&draft.input))),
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
        columns: Columns,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let now = chrono::Utc::now();
        let people = self.app_state.read(cx).spaces.presence.get(&space.id);
        let draft = self
            .new_entry
            .as_ref()
            .filter(|draft| draft.space_id == space.id && draft.parent == parent);
        let empty = contents.folders.is_empty() && contents.files.is_empty() && draft.is_none();
        if empty && !truncated {
            let title = if parent == ROOT {
                "My Space is empty"
            } else {
                "This folder is empty"
            };
            let detail = if parent == ROOT {
                "Create a file or drag files here to copy them into My Space."
            } else {
                ""
            };
            let actions =
                Some(
                    h_flex()
                        .gap_2()
                        .child(
                            secondary_button("spaces-empty-file")
                                .label("New file")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_new_entry(true, window, cx)
                                })),
                        )
                        .child(
                            secondary_button("spaces-empty-folder")
                                .label("New folder")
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
                    // A folder says when a bot is at work in a file somewhere inside it.
                    let inside = format!("{}/", folder.entry.path);
                    let working = people.and_then(|people| {
                        people.iter().find(|p| {
                            p.path
                                .as_deref()
                                .is_some_and(|path| path.starts_with(&inside))
                        })
                    });
                    self.entry_row(space, folder.entry, parent, working, now, columns, rush, cx)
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
        rows.extend(contents.files.iter().take(self.file_limit).map(|file| {
            let working = people.and_then(|people| {
                people
                    .iter()
                    .find(|p| p.path.as_deref() == Some(file.path.as_str()))
            });
            self.entry_row(space, file, parent, working, now, columns, rush, cx)
        }));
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

    /// The current folder's files in the main column, and
    /// what happens around them in the side panel (or under the files in a narrow window).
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
        let panel = self.render_presence(space, rush, cx);
        let (side, stacked) = if work >= super::panel::PANEL_DOCK_MIN {
            (panel.map(|section| self.render_panel(section, rush)), None)
        } else {
            (None, panel)
        };
        let file_width = work
            - 2.0 * f32::from(padding)
            - if side.is_some() {
                super::panel::PANEL_WIDTH
            } else {
                0.0
            };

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

        let mut tools = h_flex().flex_shrink_0().items_center().gap_1();
        let listing = match tree {
            Some(Load::Ready(_)) if !mount_available => self
                .unavailable(
                    "Check that your personal folder is accessible on this computer.",
                    &rush,
                    cx,
                )
                .py_8()
                .into_any_element(),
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
                tools = tools.child(div().ml_1().child(self.render_new_menu(cx)));
                v_flex()
                    .gap_2()
                    .child(self.listing(
                        space,
                        &parent,
                        &contents,
                        tree.truncated,
                        Columns {
                            who: file_width >= WHO_COLUMN_MIN,
                            size: file_width >= SIZE_COLUMN_MIN,
                        },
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
                    "Your personal folder couldn't be found on this computer.",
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
                        .min_h(px(28.0))
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().px(px(2.0)).child(
                            crate::theme::section_label(
                                if at_root { "Files" } else { "In this folder" },
                                &rush,
                            ),
                        ))
                        .child(tools),
                )
                .child(listing);
        let main = div()
            .id("spaces-body")
            .flex_1()
            .min_w_0()
            .h_full()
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
                    .child(files)
                    .children(stacked),
            );
        h_flex()
            .size_full()
            .child(main)
            .when_some(side, |row, side| row.child(side))
            .into_any_element()
    }
}

/// Side padding of the header trail's links. The header starts the trail this much early, so
/// its first word lines up with other pages' titles.
pub(super) const TRAIL_PAD_X: f32 = 6.0;
/// Side inset of list rows, so icons, names and labels line up down the page.
pub(super) const ROW_PAD_X: f32 = 2.0;
/// Trailing columns of a file row.
const WHO_WIDTH: f32 = 132.0;
const SIZE_WIDTH: f32 = 64.0;
const WHEN_WIDTH: f32 = 64.0;
/// The files column is wide enough for every trailing column from this width.
const SIZE_COLUMN_MIN: f32 = 560.0;
const WHO_COLUMN_MIN: f32 = 440.0;

/// Which trailing columns a file row shows. A bot at work in a file always shows.
#[derive(Clone, Copy)]
pub(super) struct Columns {
    who: bool,
    size: bool,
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
    fn trail_hides_mount_and_preserves_folder_targets() {
        assert!(ancestors(ROOT).is_empty());
        assert_eq!(
            ancestors("Photos/2026"),
            vec![("Photos", "Photos"), ("Photos/2026", "2026")]
        );
        assert_eq!(display_local_path(ROOT), MY_SPACE);
        assert_eq!(display_local_path("Photos/2026"), "My Space/Photos/2026");
    }
}
