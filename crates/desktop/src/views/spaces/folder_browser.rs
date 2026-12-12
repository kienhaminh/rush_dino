//! Browse one physical directory at a time. All writes target the directory being shown.
use super::*;
use crate::models::spaces::{
    FolderContents, FolderPreview, TreeEntry, entry_detail, entry_meta, file_name, folder_contents,
    parent_path,
};
use crate::theme::ghost_button;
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
        self.target_folder = Some((space_id.to_owned(), path.to_owned()));
        self.reset_listing();
        cx.notify();
    }

    fn location(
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
        route.push(("", space.name.as_str()));
        route.reverse();

        let mut trail = h_flex().min_w_0().flex_1().items_center().gap_1().child(
            ghost_button("spaces-back")
                .label("All spaces")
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
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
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

    fn folder_tile(
        &self,
        space: &FolderSpace,
        folder: &FolderPreview<'_>,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let entry = folder.entry;
        let body = v_flex()
            .flex_1()
            .flex_basis(px(205.0))
            .min_w_0()
            .max_w(px(305.0))
            .p_3()
            .gap_2()
            .rounded(RADIUS_LG)
            .bg(rush.item)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(KitIcon::Folder)
                            .size(px(18.0))
                            .text_color(rush.icon),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                if entry.path == "@local" && entry.device_name.is_some() {
                                    "Local files"
                                } else {
                                    entry.name()
                                }
                                .to_owned(),
                            ),
                    )
                    .when(entry.device_name.is_some(), |row| {
                        row.child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(entry.device_name.clone().unwrap_or_default()),
                        )
                    })
                    .when(entry.child_count.is_some(), |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(entry_detail(entry)),
                        )
                    }),
            )
            .when(!folder.sample.is_empty(), |tile| {
                tile.child(
                    div()
                        .truncate()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(folder.sample.join(" · ")),
                )
            });
        self.entry_surface(body, space, entry, rush, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn browser_file(
        &self,
        space: &FolderSpace,
        file: &TreeEntry,
        parent: &str,
        working: Option<&SpacePresence>,
        now: chrono::DateTime<chrono::Utc>,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut detail = if self.filter != FileFilter::All && file.parent() != parent {
            let folder = file
                .parent()
                .strip_prefix(parent)
                .unwrap_or(file.parent())
                .trim_start_matches('/');
            format!("{} · {}", entry_detail(file), display_local_path(folder))
        } else {
            entry_detail(file)
        };
        // A Knowledge page says whether the team reads it and whether it needs a look.
        if let Some(knowledge) = self.knowledge_file(space, file, cx) {
            for tag in knowledge.tags() {
                detail.push_str(" · ");
                detail.push_str(tag);
            }
        }
        let body = h_flex()
            .px_2()
            .h(px(ROW_HEIGHT))
            .items_center()
            .gap_3()
            .rounded(RADIUS_SM)
            .child(file_icon(kind_icon(file.kind), false, rush))
            .when(file.device_name.is_some(), |row| {
                row.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(file.device_name.clone().unwrap_or_default()),
                )
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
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
                            .child(detail),
                    ),
            )
            .child(
                match working {
                    Some(p) => div().text_color(rush.accent_text).child(format!(
                        "{} is {}",
                        if p.bot_name.is_empty() {
                            &p.bot_id
                        } else {
                            &p.bot_name
                        },
                        working_verb(file.kind)
                    )),
                    None => div()
                        .text_color(rush.text_subtle)
                        .child(entry_meta(file, now)),
                }
                .min_w_0()
                .max_w(px(160.0))
                .truncate()
                .text_size(TYPE_MICRO),
            );
        self.entry_surface(body, space, file, rush, cx)
    }

    fn listing(
        &self,
        space: &FolderSpace,
        parent: &str,
        contents: &FolderContents<'_>,
        truncated: bool,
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
        let mut list = v_flex().w_full().min_w_0().gap_5();
        if let Some(draft) = draft {
            list = list.child(
                v_flex()
                    .gap_2()
                    .child(section_heading(
                        if draft.rename_from.is_some() {
                            "Rename"
                        } else if draft.knowledge {
                            "New Knowledge page"
                        } else if draft.is_file {
                            "New file"
                        } else {
                            "New folder"
                        },
                        rush,
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(file_icon(
                                if draft.is_file {
                                    KitIcon::FileText
                                } else {
                                    KitIcon::Folder
                                },
                                !draft.is_file,
                                rush,
                            ))
                            .child(
                                div()
                                    .w(px(220.0))
                                    .child(field_control(Input::new(&draft.input))),
                            ),
                    ),
            );
        }
        if !contents.folders.is_empty() {
            list = list.child(
                v_flex()
                    .gap_2()
                    .child(section_heading("Folders", rush))
                    .child(
                        h_flex().gap_2().flex_wrap().items_stretch().children(
                            contents
                                .folders
                                .iter()
                                .take(self.folder_limit)
                                .map(|folder| self.folder_tile(space, folder, rush, cx)),
                        ),
                    )
                    .when(contents.folders.len() > self.folder_limit, |group| {
                        group.child(
                            div().child(
                                ghost_button("more-folders")
                                    .label("Show more folders")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.folder_limit += FOLDER_PAGE;
                                        cx.notify();
                                    })),
                            ),
                        )
                    }),
            );
        }
        if !contents.files.is_empty() {
            list = list.child(
                v_flex()
                    .gap_1()
                    .child(section_heading("Files", rush))
                    .children(contents.files.iter().take(self.file_limit).map(|file| {
                        let working = people.and_then(|people| {
                            people
                                .iter()
                                .find(|p| p.path.as_deref() == Some(file.path.as_str()))
                        });
                        self.browser_file(space, file, parent, working, now, rush, cx)
                    }))
                    .when(contents.files.len() > self.file_limit, |group| {
                        group.child(
                            div().child(
                                ghost_button("more-files")
                                    .label("Show more files")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.file_limit += FILE_PAGE;
                                        cx.notify();
                                    })),
                            ),
                        )
                    }),
            );
        }
        list.when(empty && !truncated, |list| {
            list.child(
                v_flex()
                    .items_start()
                    .gap_2()
                    .py_3()
                    .child(section_heading(if parent.is_empty() { "This Space is empty" } else { "This folder is empty" }, rush))
                    .when(parent.is_empty(), |view| view.child(
                        div().text_size(TYPE_SECONDARY).text_color(rush.text_muted)
                            .child("Files you add and work your bots save here appear in this Space."),
                    ))
                    .when(!local_unavailable, |view| view.child(h_flex().gap_2()
                        .child(secondary_button("spaces-empty-file").label("New file")
                            .on_click(cx.listener(|this, _, window, cx| this.start_new_entry(true, window, cx))))
                        .child(action_icon("spaces-empty-folder", KitIcon::FolderPlus, "New folder")
                            .on_click(cx.listener(|this, _, window, cx| this.start_new_folder(window, cx)))))),
            )
        })
        .into_any_element()
    }

    pub(super) fn render_folder(
        &mut self,
        space: &FolderSpace,
        padding: gpui::Pixels,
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
        let mount_label = mount.map(|e| {
            if e.needs_relink {
                "Folder needs relinking".to_owned()
            } else if !e.local_available {
                format!(
                    "{} is unavailable",
                    e.device_name.as_deref().unwrap_or("Linked computer")
                )
            } else {
                format!(
                    "Linked to {}",
                    e.device_name.as_deref().unwrap_or("this computer")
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
        let show_results = at_root
            && match spaces.results.get(&space.id) {
                Some(Load::Ready(items)) => !items.is_empty(),
                Some(Load::Failed(_)) => true,
                _ => false,
            };
        let show_presence = at_root
            && spaces
                .presence
                .get(&space.id)
                .is_some_and(|p| !p.is_empty());

        let mut header = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px(padding)
            .pt(padding)
            .pb_4()
            .child(self.location(space, if missing { "" } else { &parent }, rush, cx));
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
                    header = header.child(self.render_filter_menu(contents.counts.clone(), cx));
                }
                let writable =
                    !(parent == "@local" || parent.starts_with("@local/")) || mount_available;
                header = header.when(writable, |header| {
                    header.child(self.render_new_menu(space, cx)).child(
                        primary_button("spaces-add-files")
                            .label(if parent.is_empty() {
                                "Add files"
                            } else if parent == "@local" || parent.starts_with("@local/") {
                                "Copy files here"
                            } else {
                                "Add to server"
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.upload(window, cx))),
                    )
                });
                v_flex()
                    .gap_2()
                    .child(self.listing(space, &parent, &contents, tree.truncated, rush, cx))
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
        // Dreaming's proposals wait at the top of the Space, above its folders.
        let proposals = if at_root && !missing {
            self.render_proposals(space, rush, cx)
        } else {
            None
        };
        let id = space.id.clone();
        v_flex()
            .size_full()
            .child(header)
            .when(
                !at_root
                    && (parent == "@local" || parent.starts_with("@local/"))
                    && !mount_available,
                |page| {
                    page.child(
                        div()
                            .px(padding)
                            .pb_3()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_subtle)
                            .child(
                                mount_label
                                    .clone()
                                    .unwrap_or_else(|| "Linked computer is unavailable".into()),
                            ),
                    )
                },
            )
            .when(
                at_root
                    && !legacy
                    && !missing
                    && mount.is_none_or(|m| {
                        m.local_owner
                            || m.local_available
                            || m.needs_relink
                            || m.pending_check.is_none()
                    }),
                |page| {
                    let id = space.id.clone();
                    page.child(
                        h_flex()
                            .px(padding)
                            .pb_3()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child(mount_label.clone().unwrap_or_else(|| {
                                        "Link a folder to keep work files on this computer.".into()
                                    })),
                            )
                            .when(mount.is_none_or(|m| m.needs_relink), |row| {
                                row.child(
                                    secondary_button("space-link-local")
                                        .label(if mount.is_some() {
                                            "Relink folder"
                                        } else {
                                            "Link on this computer"
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.link_local(window, cx)
                                        })),
                                )
                            })
                            .when(
                                mount.is_some_and(|m| m.local_owner || m.local_available),
                                |row| {
                                    row.child(
                                        action_icon(
                                            "space-refresh-local",
                                            KitIcon::RefreshCw,
                                            "Refresh files",
                                        )
                                        .on_click(
                                            cx.listener({
                                                let id = id.clone();
                                                move |this, _, _, cx| {
                                                    this.app_state.update(cx, |state, cx| {
                                                        if let Some(api) = &state.api {
                                                            api.refresh_local(&id);
                                                        }
                                                        state.load_space_tree(&id, cx)
                                                    })
                                                }
                                            }),
                                        ),
                                    )
                                    .child(
                                        secondary_button("space-disconnect-local")
                                            .label("Disconnect")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let answer = window.prompt(
                                            gpui::PromptLevel::Warning,
                                            "Disconnect this folder?",
                                            Some("The folder and its files stay on the computer."),
                                            &["Disconnect", "Cancel"],
                                            cx,
                                        );
                                                let state = this.app_state.clone();
                                                let id = id.clone();
                                                cx.spawn(async move |_, cx| {
                                                    if answer.await == Ok(0) {
                                                        state.update(cx, |state, cx| {
                                                            state.space_unlink_local(id, cx)
                                                        });
                                                    }
                                                })
                                                .detach();
                                            })),
                                    )
                                },
                            ),
                    )
                },
            )
            .when_some(
                mount.and_then(|m| m.pending_check.clone()),
                |page, check| {
                    let id = space.id.clone();
                    page.child(
                        h_flex()
                            .px(padding)
                            .pb_3()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child(check.label()),
                            )
                            .child(ghost_button("cancel-space-check").label("Cancel").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.app_state.update(cx, |state, cx| {
                                        state.cancel_space_check(&id, check.id.clone(), cx)
                                    });
                                }),
                            )),
                    )
                },
            )
            .when(sending && action_error.is_none(), |page| {
                page.child(
                    div()
                        .px(padding)
                        .pb_3()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_subtle)
                        .child("Sending files to the server…"),
                )
            })
            .when_some(action_error, |page, err| {
                page.child(
                    div()
                        .px(padding)
                        .pb_3()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child(err),
                )
            })
            .when_some(action_notice, |page, notice| {
                page.child(
                    div()
                        .px(padding)
                        .pb_3()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_subtle)
                        .child(notice),
                )
            })
            .child(
                div()
                    .id("spaces-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.folder_scroll)
                    .when(matches!(tree, Some(Load::Ready(_))), |body| {
                        body.on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                            if !(parent == "@local" || parent.starts_with("@local/"))
                                || mount_available
                            {
                                this.import_drop(&id, &parent, paths, window, cx);
                            }
                        }))
                    })
                    .child(
                        v_flex()
                            .px(padding)
                            .pb(padding)
                            .gap_5()
                            .when_some(proposals, |body, proposals| body.child(proposals))
                            .child(listing)
                            .when(show_results, |body| {
                                body.child(
                                    v_flex()
                                        .gap(px(SECTION_GAP))
                                        .child(section_heading("Results", rush))
                                        .child(self.render_results(space, rush, cx)),
                                )
                            })
                            .when(at_root, |body| {
                                body.child(
                                    v_flex()
                                        .gap(px(SECTION_GAP))
                                        .child(section_heading("Handoffs", rush))
                                        .child(self.render_handoffs(space, rush, cx)),
                                )
                            })
                            .when(show_presence, |body| {
                                body.child(
                                    v_flex()
                                        .gap(px(SECTION_GAP))
                                        .child(section_heading("Working here", rush))
                                        .child(self.render_presence(space, rush, cx)),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
}
