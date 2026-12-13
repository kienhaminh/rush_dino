//! Browse one physical directory at a time. All writes target the directory being shown.
use super::*;
use crate::models::spaces::{
    FolderContents, TreeEntry, ago, entry_detail, file_name, folder_contents, human_size,
    parent_path,
};
use crate::theme::{LIST_ROW_HEIGHT, RADIUS_CONTROL_SM, ghost_button, grouped_list};
use gpui::Div;

pub(super) const FOLDER_PAGE: usize = 12;
pub(super) const FILE_PAGE: usize = 50;

impl SpacesView {
    pub(super) fn reset_listing(&mut self) {
        self.folder_scroll.set_offset(Default::default());
        self.folder_limit = FOLDER_PAGE;
        self.file_limit = FILE_PAGE;
    }

    fn browse(&mut self, space_id: &str, path: &str, cx: &mut Context<Self>) {
        self.new_entry = None;
        self.filter = FileFilter::All;
        if self.app_state.read(cx).spaces.selected.is_none() {
            self.open_space(space_id, cx);
        }
        self.target_folder = Some((space_id.to_owned(), path.to_owned()));
        self.reset_listing();
        cx.notify();
    }

    /// The header's trail: Spaces, the Space, then each folder down to the one shown.
    pub(super) fn location(
        &self,
        space: &FolderSpace,
        parent: &str,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut route = vec![];
        let mut path = parent;
        while !path.is_empty() {
            route.push((
                path,
                if path == "@local"
                    && self
                        .app_state
                        .read(cx)
                        .spaces
                        .trees
                        .get(&space.id)
                        .and_then(Load::ready)
                        .is_some_and(|tree| {
                            tree.entries
                                .iter()
                                .any(|e| e.path == "@local" && e.device_name.is_some())
                        })
                {
                    "Local files"
                } else {
                    file_name(path)
                },
            ));
            path = parent_path(path);
        }
        if !space.is_personal() {
            route.push(("", space.name.as_str()));
        }
        route.reverse();

        let mut trail = h_flex().min_w_0().flex_1().items_center().gap_0p5().child(
            ghost_button("spaces-back")
                .px(px(TRAIL_PAD_X))
                .label(super::MY_SPACE)
                .on_click(cx.listener(|this, _, _, cx| this.show_overview(cx))),
        );
        for (index, &(path, name)) in route.iter().enumerate() {
            if route.len() > 4 && index > 1 && index < route.len() - 2 {
                continue;
            }
            trail = trail.child(
                Icon::new(IconName::ChevronRight)
                    .size(px(12.0))
                    .flex_shrink_0()
                    .text_color(rush.text_subtle),
            );
            if index + 1 == route.len() {
                trail = trail.child(
                    crate::theme::toolbar_title(div())
                        .min_w_0()
                        .px(px(TRAIL_PAD_X))
                        .truncate()
                        .text_color(rush.text)
                        .child(name.to_owned()),
                );
            } else if route.len() > 4 && index == 1 {
                let ancestors: Vec<_> = route[1..route.len() - 2]
                    .iter()
                    .map(|(path, name)| (path.to_string(), name.to_string()))
                    .collect();
                let entity = cx.entity().downgrade();
                let id = space.id.clone();
                trail = trail.child(
                    action_icon("spaces-ancestors", KitIcon::Ellipsis, "Parent folders")
                        .dropdown_menu(move |menu, _, _| {
                            ancestors.iter().fold(menu, |menu, (path, name)| {
                                let (entity, id, path) = (entity.clone(), id.clone(), path.clone());
                                menu.item(PopupMenuItem::new(name.clone()).on_click(
                                    move |_, _, cx| {
                                        let _ = entity
                                            .update(cx, |this, cx| this.browse(&id, &path, cx));
                                    },
                                ))
                            })
                        }),
                );
            } else {
                let (id, path) = (space.id.clone(), path.to_owned());
                trail = trail.child(
                    ghost_button(("spaces-ancestor", index))
                        .px(px(TRAIL_PAD_X))
                        .max_w(px(136.0))
                        .min_w_0()
                        .child(div().min_w_0().truncate().child(name.to_owned()))
                        .on_click(cx.listener(move |this, _, _, cx| this.browse(&id, &path, cx))),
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
        let is_local = entry.device_name.is_some();
        let mount_root = is_local && path == "@local";
        let mount = self
            .app_state
            .read(cx)
            .spaces
            .trees
            .get(&space.id)
            .and_then(Load::ready)
            .and_then(|tree| tree.entries.iter().find(|e| e.path == "@local"));
        let available = !is_local || mount.is_some_and(|e| e.local_available && !e.needs_relink);
        let detail = entry_detail(entry);
        let can_move = mount.is_some_and(|e| e.local_available && !e.needs_relink)
            && !folder
            && !matches!(
                entry.kind,
                crate::models::spaces::FileKind::Canvas | crate::models::spaces::FileKind::Video
            )
            && (is_local || space.managed);
        let can_copy_markdown = !is_local
            && entry.kind == crate::models::spaces::FileKind::Text
            && entry
                .name()
                .rsplit_once('.')
                .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("txt"));
        let absolute = std::path::Path::new(&space.path).join(&entry.path);
        let knowledge = if folder {
            None
        } else {
            self.knowledge_file(space, entry, cx)
        };
        let app_state = self.app_state.clone();
        let entity = cx.entity().downgrade();
        // On a server elsewhere the folder is not on this computer.
        let local = !is_local && !self.app_state.read(cx).server_is_remote();
        body.id(SharedString::from(format!("space-entry-{id}/{path}")))
            .tab_index(0)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(rush.accent))
            .cursor_pointer()
            .hover(|s| s.bg(rush.item_raised))
            .on_click(cx.listener(move |this, _, _, cx| {
                if folder {
                    this.browse(&open_id, &open_path, cx);
                } else if available {
                    this.app_state.update(cx, |state, cx| {
                        state.open_file_window(&open_id, &open_path, cx)
                    });
                }
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                if available {
                    this.import_drop(&drop_id, &drop_target, paths, window, cx);
                }
            }))
            .context_menu(move |menu, _, _| {
                let absolute = absolute.clone();
                let (app_state, id, path) = (app_state.clone(), id.clone(), path.clone());
                menu.when_some(knowledge.clone(), |menu, file| {
                    super::knowledge::file_menu(menu, app_state.clone(), file)
                })
                .when(can_copy_markdown && available && !mount_root, |menu| {
                    let (state, id, path) = (app_state.clone(), id.clone(), path.clone());
                    menu.item(PopupMenuItem::new("Create Markdown copy").on_click(
                        move |_, _, cx| {
                            state.update(cx, |state, cx| {
                                state.space_markdown_copy(&id, path.clone(), cx)
                            });
                        },
                    ))
                })
                .when(is_local && !mount_root && available, |menu| {
                    let (entity, id, path) = (entity.clone(), id.clone(), path.clone());
                    menu.item(
                        PopupMenuItem::new("Rename…").on_click(move |_, window, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.start_rename(id.clone(), path.clone(), !folder, window, cx)
                            });
                        }),
                    )
                })
                .when(local, |menu| {
                    menu.item(
                        PopupMenuItem::new("Show in Finder").on_click(move |_, _, _| {
                            let _ = open::that(if folder {
                                absolute.as_path()
                            } else {
                                absolute.parent().unwrap_or(&absolute)
                            });
                        }),
                    )
                    .separator()
                })
                .when(can_move, |menu| {
                    let (state, id, path) = (app_state.clone(), id.clone(), path.clone());
                    let detail = detail.clone();
                    menu.item(
                        PopupMenuItem::new(if is_local {
                            "Copy to server…"
                        } else {
                            "Copy to this computer…"
                        })
                        .on_click(move |_, window, cx| {
                            let answer = window.prompt(
                                gpui::PromptLevel::Warning,
                                if is_local {
                                    "Copy this file to the server?"
                                } else {
                                    "Copy this file to this computer?"
                                },
                                Some(&format!(
                                    "{} · {}. The original stays in place.",
                                    file_name(&path),
                                    detail
                                )),
                                &["Copy file", "Cancel"],
                                cx,
                            );
                            let (state, id, path) = (state.clone(), id.clone(), path.clone());
                            cx.spawn(async move |cx| {
                                if answer.await == Ok(0) {
                                    state.update(cx, |state, cx| {
                                        state.space_relocate_file(id, path, cx)
                                    });
                                }
                            })
                            .detach();
                        }),
                    )
                })
                .when(!mount_root && available, |menu| {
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

    /// One line per folder or file: icon, name and tags, then who changed it last (or the bot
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
        let name = if entry.path == "@local" && entry.device_name.is_some() {
            "Local files"
        } else {
            entry.name()
        }
        .to_owned();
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
        // A Knowledge page says whether the team reads it and whether it needs a look.
        let tags: Vec<AnyElement> = self
            .knowledge_file(space, entry, cx)
            .map(|file| {
                file.tags()
                    .map(|(label, needs_look)| tag(label, needs_look, rush))
                    .collect()
            })
            .unwrap_or_default();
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
                            .text_size(TYPE_BODY)
                            .text_color(rush.text)
                            .child(name),
                    )
                    .when_some(place, |row, place| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(place),
                        )
                    })
                    .when_some(entry.device_name.clone(), |row, device| {
                        row.child(tag(device, false, rush))
                    })
                    .children(tags),
            )
            .when_some(who, |row, who| {
                row.child(
                    div()
                        .w(px(WHO_WIDTH))
                        .flex_shrink_0()
                        .min_w_0()
                        .text_size(TYPE_MICRO)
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
                if draft.knowledge {
                    KitIcon::BookOpen
                } else if draft.is_file {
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
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(if draft.rename_from.is_some() {
                        "Rename"
                    } else if draft.knowledge {
                        "New Knowledge page"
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
        let local_unavailable = (parent == "@local" || parent.starts_with("@local/"))
            && !self
                .app_state
                .read(cx)
                .spaces
                .trees
                .get(&space.id)
                .and_then(Load::ready)
                .and_then(|tree| tree.entries.iter().find(|entry| entry.path == "@local"))
                .is_some_and(|entry| entry.local_available && !entry.needs_relink);
        if empty && !truncated {
            return v_flex()
                .items_start()
                .gap_2()
                .px(px(ROW_PAD_X))
                .py_5()
                .rounded(RADIUS_LG)
                .bg(rush.item)
                .child(section_heading(
                    if space.is_personal() && parent.is_empty() {
                        "My Space is empty"
                    } else if parent.is_empty() {
                        "This Space is empty"
                    } else {
                        "This folder is empty"
                    },
                    rush,
                ))
                .when(parent.is_empty(), |view| {
                    view.child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(
                                "Files you add and work your bots save here appear in this Space.",
                            ),
                    )
                })
                .when(!local_unavailable, |view| {
                    view.child(
                        h_flex()
                            .pt_1()
                            .gap_2()
                            .child(
                                secondary_button("spaces-empty-file")
                                    .label("New file")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_new_entry(true, window, cx)
                                    })),
                            )
                            .child(
                                action_icon(
                                    "spaces-empty-folder",
                                    KitIcon::FolderPlus,
                                    "New folder",
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| this.start_new_folder(window, cx),
                                )),
                            ),
                    )
                })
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
        grouped_list(rows, &rush).into_any_element()
    }

    /// The open Space: Dreaming's proposals and the folder's files in the main column, and
    /// what happens around them in the side panel (or under the files in a narrow window).
    pub(super) fn render_folder(
        &mut self,
        space: &FolderSpace,
        padding: gpui::Pixels,
        layout: SpaceLayout,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app_state = self.app_state.clone();
        let spaces = &app_state.read(cx).spaces;
        let tree = spaces.trees.get(&space.id);
        let missing = spaces.tree_folder_missing(&space.id);
        let action_error = spaces.action_error.clone();
        let action_notice = spaces.action_notice.clone();
        let sending = spaces.sending > 0;
        let mount = tree
            .and_then(Load::ready)
            .and_then(|tree| tree.entries.iter().find(|e| e.path == "@local"));
        let legacy = mount.is_some_and(|e| e.device_name.is_none());
        let mount_available = legacy || mount.is_some_and(|e| e.local_available && !e.needs_relink);
        let unavailable_label = mount
            .filter(|e| e.needs_relink || !e.local_available)
            .map(|e| {
                if e.needs_relink {
                    "This folder needs relinking. Relink it from This computer.".to_owned()
                } else {
                    format!(
                        "{} is unavailable.",
                        e.device_name.as_deref().unwrap_or("The linked computer")
                    )
                }
            });
        let mut parent = self.target(&space.id);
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
            self.target_folder = Some((space.id.clone(), parent.clone()));
        }
        let at_root = parent.is_empty() || missing;
        let home = space.is_personal() && spaces.selected.is_none();
        let in_local = parent == "@local" || parent.starts_with("@local/");

        let mut tools = h_flex().flex_shrink_0().items_center().gap_1();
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
                if !home && (!in_local || mount_available) {
                    tools = tools.child(self.render_new_menu(space, cx)).child(
                        primary_button("spaces-add-files")
                            .ml_1()
                            .label(if parent.is_empty() {
                                "Add files"
                            } else if in_local {
                                "Copy files here"
                            } else {
                                "Add to server"
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.upload(window, cx))),
                    );
                }
                v_flex()
                    .gap_2()
                    .child(self.listing(
                        space,
                        &parent,
                        &contents,
                        tree.truncated,
                        layout.columns,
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
            Some(Load::Failed(TreeError::Other(err))) => note(err, rush.danger),
            Some(Load::Failed(TreeError::FolderMissing)) => {
                self.render_missing_folder(space, rush, cx)
            }
            _ => note("Reading the folder…", rush.text_subtle),
        };
        // Dreaming's proposals wait at the top of the Space, above its files.
        let proposals = if at_root && !missing {
            self.render_proposals(space, rush, cx)
        } else {
            None
        };
        let panel = self.panel_sections(space, rush, cx);
        let (side, stacked) = if layout.docked && !panel.is_empty() {
            (Some(self.render_panel(panel, rush)), Vec::new())
        } else {
            (None, panel)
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
                .when(in_local && !mount_available && !at_root, |files| {
                    files.child(note(
                        &unavailable_label
                            .clone()
                            .unwrap_or_else(|| "The linked computer is unavailable.".into()),
                        rush.text_subtle,
                    ))
                })
                .child(listing);
        let main = div()
            .id("spaces-body")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.folder_scroll)
            .when(matches!(tree, Some(Load::Ready(_))), |body| {
                body.on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                    if !(parent == "@local" || parent.starts_with("@local/")) || mount_available {
                        this.import_drop(&id, &parent, paths, window, cx);
                    }
                }))
            })
            .child(
                v_flex()
                    .px(padding)
                    .pt_2()
                    .pb(padding)
                    .gap_6()
                    .when(sending && action_error.is_none(), |body| {
                        body.child(note("Sending files to the server…", rush.text_subtle))
                    })
                    .when_some(action_error, |body, err| {
                        body.child(note(&err, rush.danger))
                    })
                    .when_some(action_notice, |body, notice| {
                        body.child(note(&notice, rush.text_subtle))
                    })
                    .when_some(proposals, |body, proposals| body.child(proposals))
                    .child(files)
                    .when(home, |body| body.child(self.overview_sections(rush, cx)))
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
const ROW_PAD_X: f32 = 14.0;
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

/// How the open Space fits the window: the side panel docked or stacked under the files,
/// and the file rows' trailing columns.
#[derive(Clone, Copy)]
pub(super) struct SpaceLayout {
    pub docked: bool,
    columns: Columns,
}

impl SpaceLayout {
    /// `work` is the page's width beside the rail and sidebar.
    pub(super) fn for_width(work: f32, padding: f32) -> Self {
        let docked = work >= super::panel::PANEL_DOCK_MIN;
        let files = work
            - 2.0 * padding
            - if docked {
                super::panel::PANEL_WIDTH
            } else {
                0.0
            };
        Self {
            docked,
            columns: Columns {
                who: files >= WHO_COLUMN_MIN,
                size: files >= SIZE_COLUMN_MIN,
            },
        }
    }
}

/// A short label beside a file name: shared with the team, a linked computer, or a page that
/// needs a look (`needs_look`, in the attention color).
fn tag(label: impl Into<SharedString>, needs_look: bool, rush: RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .h(px(18.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(RADIUS_CONTROL_SM)
        .bg(if needs_look {
            rush.attention_surface
        } else {
            rush.fill
        })
        .text_color(if needs_look {
            rush.attention
        } else {
            rush.text_muted
        })
        .text_size(TYPE_MICRO)
        .line_height(px(14.0))
        .child(label.into())
        .into_any_element()
}

/// A right-aligned trailing column of a file row.
fn column(text: String, width: f32, rush: RushTheme) -> AnyElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .justify_end()
        .text_size(TYPE_MICRO)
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
        .w_full()
        .h(LIST_ROW_HEIGHT)
        .px(px(ROW_PAD_X))
        .items_center()
        .cursor_pointer()
        .hover(|s| s.bg(rush.item_raised))
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(label)
        .on_click(on_click)
        .into_any_element()
}
