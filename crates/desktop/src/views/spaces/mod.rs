//! Spaces opens on the folder overview. Each selected folder shows its files, saved Results
//! and active bots.

mod folder_browser;
mod load;
mod overview;
mod policies;
mod promotions;
mod releases;
mod server_folders;

use std::collections::HashSet;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, ExternalPaths, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, h_flex,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::spaces::{
    FileFilter, FolderSpace, Load, NewFileKind, ShareState, SpacePresence, SpaceResult, TreeError,
    pending_promotions, presence_line, share_state, valid_entry_name,
};
use crate::shell::page_sidebar::{
    collapsible_page, header_icon_button, notch_width_for, sidebar_header_with, sidebar_toggle,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, PAGE_SIDEBAR_WIDTH, RADIUS_LG, RADIUS_PILL, RADIUS_SM, RushTheme,
    TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, action_icon, field_control, primary_button,
    secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::composer::kind_icon;

const ROW_HEIGHT: f32 = 47.0;
const SEARCH_PAGE_SIZE: usize = 20;
/// Space between a column label and its list.
const SECTION_GAP: f32 = 6.0;

/// The inline editor for a new file or folder.
struct NewEntryDraft {
    space_id: String,
    parent: String,
    is_file: bool,
    rename_from: Option<String>,
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub struct SpacesView {
    app_state: Entity<AppState>,
    filter: FileFilter,
    knowledge_open: bool,
    knowledge_authoring: bool,
    release_history: bool,
    knowledge_title: Entity<InputState>,
    knowledge_path: Entity<InputState>,
    /// Why the operator rejects or undoes one of Dreaming's proposals.
    knowledge_reason: Entity<InputState>,
    library_search: Entity<InputState>,
    /// The directory currently shown, scoped to its Space.
    target_folder: Option<(String, String)>,
    new_entry: Option<NewEntryDraft>,
    new_space: Option<Entity<InputState>>,
    new_space_subscription: Option<Subscription>,
    search: Entity<InputState>,
    search_limit: usize,
    overview_scroll: gpui::ScrollHandle,
    folder_scroll: gpui::ScrollHandle,
    folder_limit: usize,
    file_limit: usize,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SpacesView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search spaces and files"));
        let knowledge_title = cx.new(|cx| InputState::new(window, cx).placeholder("Page title"));
        let knowledge_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("Path, e.g. notes/lesson.md"));
        let knowledge_reason =
            cx.new(|cx| InputState::new(window, cx).placeholder("Reason for rejecting or undoing"));
        let library_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Library"));
        let library_search_sub = cx.subscribe(&library_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let search_sub = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_limit = SEARCH_PAGE_SIZE;
                this.overview_scroll.set_offset(Default::default());
                cx.notify();
            }
        });
        let state_sub = cx.observe(&app_state, |_, state, cx| {
            if state.read(cx).active_section == NavSection::Spaces {
                cx.notify();
            }
        });
        Self {
            app_state,
            filter: FileFilter::All,
            knowledge_open: false,
            knowledge_authoring: false,
            release_history: false,
            knowledge_title,
            knowledge_path,
            knowledge_reason,
            library_search,
            target_folder: None,
            new_entry: None,
            new_space: None,
            new_space_subscription: None,
            search,
            search_limit: SEARCH_PAGE_SIZE,
            overview_scroll: gpui::ScrollHandle::new(),
            folder_scroll: gpui::ScrollHandle::new(),
            folder_limit: folder_browser::FOLDER_PAGE,
            file_limit: folder_browser::FILE_PAGE,
            focus_handle: cx.focus_handle(),
            _subscriptions: vec![state_sub, search_sub, library_search_sub],
        }
    }

    fn selected(&self, cx: &gpui::App) -> Option<FolderSpace> {
        self.app_state.read(cx).spaces.selected_space().cloned()
    }

    fn open_space(&mut self, id: &str, cx: &mut Context<Self>) {
        self.new_space = None;
        self.new_space_subscription = None;
        self.new_entry = None;
        self.filter = FileFilter::All;
        self.knowledge_open = false;
        self.knowledge_authoring = false;
        self.target_folder = None;
        self.reset_listing();
        self.app_state
            .update(cx, |state, cx| state.select_space(id, cx));
        cx.notify();
    }

    fn show_overview(&mut self, cx: &mut Context<Self>) {
        self.new_space = None;
        self.new_space_subscription = None;
        self.new_entry = None;
        self.filter = FileFilter::All;
        self.knowledge_open = false;
        self.knowledge_authoring = false;
        self.target_folder = None;
        self.app_state.update(cx, |state, cx| {
            state.spaces.selected = None;
            state.spaces.action_error = None;
            state.refresh_spaces(cx);
            cx.notify();
        });
    }

    /// The folder New and Add files act in, for the open Space.
    fn target(&self, space_id: &str) -> String {
        match &self.target_folder {
            Some((id, path)) if id == space_id => path.clone(),
            _ => String::new(),
        }
    }

    fn target_available(&self, space_id: &str, cx: &gpui::App) -> bool {
        let target = self.target(space_id);
        if target != "@local" && !target.starts_with("@local/") {
            return true;
        }
        self.app_state
            .read(cx)
            .spaces
            .trees
            .get(space_id)
            .and_then(Load::ready)
            .and_then(|tree| tree.entries.iter().find(|entry| entry.path == "@local"))
            .is_some_and(|entry| entry.local_available && !entry.needs_relink)
    }

    fn start_new_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_overview(cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Space name"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.commit_new_space(cx);
            }
        });
        self.new_space = Some(input);
        self.new_space_subscription = Some(sub);
        cx.notify();
    }

    fn commit_new_space(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.new_space.as_ref() else {
            return;
        };
        let name = input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.app_state.update(cx, |state, cx| {
                state.spaces.action_error = Some("Enter a Space name.".into());
                cx.notify();
            });
            return;
        }
        self.new_space = None;
        self.new_space_subscription = None;
        self.app_state
            .update(cx, |state, cx| state.create_space(name, cx));
        cx.notify();
    }

    fn add_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_state.read(cx).server_is_remote() {
            // This computer's picker cannot see the server's disk.
            server_folders::open_server_folder_picker(self.app_state.clone(), window, cx);
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add as Space".into()),
        });
        let app_state = self.app_state.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.into_iter().next()
            {
                app_state.update(cx, |state, cx| {
                    state.add_space(path.to_string_lossy().into_owned(), cx);
                });
            }
        })
        .detach();
    }

    fn upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else {
            return;
        };
        if !self.target_available(&space.id, cx) {
            return;
        }
        if self
            .app_state
            .read(cx)
            .spaces
            .tree_folder_missing(&space.id)
        {
            return;
        }
        let parent = self.target(&space.id);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Add files".into()),
        });
        let app_state = self.app_state.clone();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let sources = paths
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                let _ = cx.update(|window, cx| {
                    confirm_import(app_state, space.id, parent, sources, window, cx)
                });
            }
        })
        .detach();
    }

    fn link_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else {
            return;
        };
        let app_state = self.app_state.clone();
        cx.spawn_in(window, async move |_, cx| {
            let picker = cx.update(|_, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Link folder on this computer".into()),
                })
            });
            if let Ok(picker) = picker
                && let Ok(Ok(Some(paths))) = picker.await
                && let Some(path) = paths.into_iter().next()
            {
                app_state.update(cx, |state, cx| state.space_link_local(space.id, path, cx));
            }
        })
        .detach();
    }

    fn start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_new_entry(false, window, cx);
    }

    fn start_new_entry(&mut self, is_file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else {
            return;
        };
        if !self.target_available(&space.id, cx) {
            return;
        }
        if self
            .app_state
            .read(cx)
            .spaces
            .tree_folder_missing(&space.id)
        {
            return;
        }
        let parent = self.target(&space.id);
        self.filter = FileFilter::All;
        self.reset_listing();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if is_file {
                "File name"
            } else {
                "Folder name"
            })
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_new_entry(cx),
                InputEvent::Blur => this.commit_new_entry(cx),
                _ => {}
            },
        );
        self.new_entry = Some(NewEntryDraft {
            space_id: space.id,
            parent,
            is_file,
            rename_from: None,
            input,
            _subscription: sub,
        });
        cx.notify();
    }

    fn start_rename(
        &mut self,
        space_id: String,
        path: String,
        is_file: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = crate::models::spaces::parent_path(&path).to_owned();
        self.target_folder = Some((space_id.clone(), parent.clone()));
        self.filter = FileFilter::All;
        let name = crate::models::spaces::file_name(&path).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_new_entry(cx),
                _ => {}
            },
        );
        self.new_entry = Some(NewEntryDraft {
            space_id,
            parent,
            is_file,
            rename_from: Some(path),
            input,
            _subscription: sub,
        });
        cx.notify();
    }

    fn commit_new_entry(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.new_entry.take() else {
            return;
        };
        let name = draft.input.read(cx).value().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        if valid_entry_name(&name) {
            self.app_state.update(cx, |state, cx| {
                if let Some(path) = draft.rename_from {
                    let target = crate::models::spaces::join_path(&draft.parent, &name);
                    if path != target {
                        state.space_rename_local(&draft.space_id, path, target, cx);
                    }
                } else if draft.is_file {
                    let parent = if draft.parent.is_empty() && !standalone_text(&name) {
                        if !linked_here(state, &draft.space_id) {
                            state.spaces.action_error =
                                Some("Link a folder on this computer to create this file.".into());
                            cx.notify();
                            return;
                        }
                        "@local".to_owned()
                    } else {
                        draft.parent
                    };
                    state.space_new_named_file(
                        &draft.space_id,
                        parent,
                        name,
                        NewFileKind::File,
                        cx,
                    );
                } else {
                    state.space_new_folder(&draft.space_id, draft.parent, name, cx);
                }
            });
        } else {
            self.app_state.update(cx, |state, cx| {
                state.spaces.action_error = Some("Enter a valid file or folder name.".into());
                cx.notify();
            });
        }
        cx.notify();
    }

    fn new_file(&mut self, kind: NewFileKind, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else {
            return;
        };
        let mut parent = self.target(&space.id);
        if parent.is_empty()
            && matches!(
                kind,
                NewFileKind::Canvas | NewFileKind::Song | NewFileKind::Video
            )
        {
            let local = self
                .app_state
                .read(cx)
                .spaces
                .trees
                .get(&space.id)
                .and_then(Load::ready)
                .and_then(|tree| tree.entries.iter().find(|entry| entry.path == "@local"));
            match local {
                Some(entry) if entry.local_available && !entry.needs_relink => {
                    parent = "@local".into()
                }
                _ => {
                    self.app_state.update(cx, |state, cx| {
                        state.spaces.action_error =
                            Some("Link a folder on this computer to create this work file.".into());
                        cx.notify();
                    });
                    return;
                }
            }
        }
        self.app_state.update(cx, |state, cx| {
            state.space_new_file(&space.id, parent, kind, cx)
        });
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if ks.modifiers.platform && ks.modifiers.shift && ks.key == "n" {
            self.start_new_folder(window, cx);
            cx.stop_propagation();
        } else if ks.modifiers.platform && !ks.modifiers.shift && ks.key == "o" {
            self.upload(window, cx);
            cx.stop_propagation();
        }
    }

    fn search_button(&self, id: &'static str, cx: &Context<Self>) -> AnyElement {
        header_icon_button(id, KitIcon::Search, "Search spaces and files")
            .on_click(cx.listener(|this, _, window, cx| {
                if this.selected(cx).is_some() {
                    this.show_overview(cx);
                }
                this.search.update(cx, |input, cx| input.focus(window, cx));
            }))
            .into_any_element()
    }

    fn render_sidebar(&self, rush: RushTheme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let selected_id = state.spaces.selected_space().map(|s| s.id.clone());
        let busy: HashSet<String> = state
            .spaces
            .presence
            .iter()
            .filter(|(_, p)| !p.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        let loaded = state.spaces.loaded;
        let list_error = state.spaces.list_error.clone();

        let trailing = vec![
            header_icon_button("spaces-add", KitIcon::Plus, "Create a Space")
                .on_click(cx.listener(|this, _, window, cx| this.start_new_space(window, cx)))
                .into_any_element(),
            self.search_button("spaces-search", cx),
        ];

        let rows: Vec<AnyElement> = state
            .spaces
            .list
            .iter()
            .map(|space| {
                let selected = selected_id.as_deref() == Some(space.id.as_str());
                let active = busy.contains(&space.id);
                let id = space.id.clone();
                let remove_id = space.id.clone();
                let space_name = space.name.clone();
                let folder = space.path.clone();
                let missing = state.spaces.tree_folder_missing(&space.id);
                let managed = space.managed;
                // A Space on a server elsewhere has no folder on this computer to show.
                let remote = state.server_is_remote();
                let app_state = self.app_state.clone();
                h_flex()
                    .id(SharedString::from(format!("space-row-{}", space.id)))
                    .h(px(30.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .when(selected, |s| s.bg(rush.selection))
                    .when(!selected, |s| s.hover(|s| s.bg(rush.fill)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_space(&id, cx);
                    }))
                    .child(
                        Icon::new(KitIcon::Folder)
                            .size(px(16.0))
                            .text_color(rush.icon),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_BODY)
                            .text_color(rush.text)
                            .child(space.name.clone()),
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
                            menu.item(PopupMenuItem::new("Show in Finder").on_click(
                                move |_, _, _| {
                                    let _ = open::that(&folder);
                                },
                            ))
                            .separator()
                        })
                        .item(
                            PopupMenuItem::new("Remove from RushDino").on_click(
                                move |_, window, cx| {
                                    confirm_remove_space(
                                        app_state.clone(),
                                        remove_id.clone(),
                                        &name,
                                        managed,
                                        window,
                                        cx,
                                    );
                                },
                            ),
                        )
                    })
                    .into_any_element()
            })
            .collect();

        v_flex()
            .w(px(PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(sidebar_header_with(
                "spaces-sidebar-header",
                trailing,
                window,
            ))
            .child(
                div()
                    .id("spaces-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .px_2()
                            .pb_3()
                            .gap_px()
                            .child(
                                div()
                                    .h(px(28.0))
                                    .pt_2()
                                    .px(px(10.0))
                                    .text_size(TYPE_SECONDARY)
                                    .text_color(rush.text_subtle)
                                    .child("Spaces"),
                            )
                            .children(rows)
                            .when(
                                loaded && self.app_state.read(cx).spaces.list.is_empty(),
                                |this| {
                                    this.child(
                                        div()
                                            .px(px(10.0))
                                            .py_2()
                                            .text_size(TYPE_SECONDARY)
                                            .text_color(rush.text_subtle)
                                            .child("No Spaces yet. Create one with +."),
                                    )
                                },
                            )
                            .when_some(list_error, |this, err| {
                                this.child(
                                    div()
                                        .px(px(10.0))
                                        .py_2()
                                        .text_size(TYPE_SECONDARY)
                                        .text_color(rush.danger)
                                        .child(err),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_new_menu(&self, space: &FolderSpace, cx: &Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let target = self.target(&space.id);
        let import_label = if target.is_empty() {
            "Add files…"
        } else if target == "@local" || target.starts_with("@local/") {
            "Copy files here…"
        } else {
            "Add files to server…"
        };
        let header = if target.is_empty() {
            format!("New in {}", space.name)
        } else {
            format!("New in {}/", display_local_path(&target))
        };
        let item = |label: &'static str, icon: KitIcon, shortcut: &'static str| {
            PopupMenuItem::element(move |_, cx| {
                let rush = *cx.rush_theme();
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(icon).size(px(15.0)).text_color(rush.icon))
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(shortcut),
                    )
            })
        };
        action_icon("spaces-new", KitIcon::Plus, "Create a file or folder")
            .dropdown_menu(move |menu, _, _| {
                let on = |f: fn(&mut SpacesView, &mut Window, &mut Context<SpacesView>)| {
                    let entity = entity.clone();
                    move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                        let _ = entity.update(cx, |this, cx| f(this, window, cx));
                    }
                };
                menu.min_w(px(230.0))
                    .label(header.clone())
                    .item(
                        item("Folder", KitIcon::Folder, "⇧⌘N")
                            .on_click(on(|this, window, cx| this.start_new_folder(window, cx))),
                    )
                    .item(
                        item("File", KitIcon::FileText, "").on_click(on(|this, window, cx| {
                            this.start_new_entry(true, window, cx)
                        })),
                    )
                    .separator()
                    .item(
                        item("Canvas", KitIcon::PanelsTopLeft, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Canvas, cx))),
                    )
                    .item(
                        item("Video", KitIcon::Play, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Video, cx))),
                    )
                    .item(
                        item("Song", KitIcon::Music, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Song, cx))),
                    )
                    .item(
                        item("Markdown document", KitIcon::FileText, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Doc, cx))),
                    )
                    .separator()
                    .item(
                        item(import_label, KitIcon::Upload, "⌘O")
                            .on_click(on(|this, window, cx| this.upload(window, cx))),
                    )
            })
            .into_any_element()
    }

    fn render_filter_menu(
        &self,
        filters: Vec<(FileFilter, usize)>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity().downgrade();
        let selected = self.filter;
        let label = |filter: FileFilter| {
            if filter == FileFilter::All {
                "All files"
            } else {
                filter.label()
            }
        };
        secondary_button("spaces-file-filter")
            .label(label(selected))
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                filters
                    .iter()
                    .fold(menu.label("File type"), |menu, &(filter, count)| {
                        let entity = entity.clone();
                        menu.item(
                            PopupMenuItem::new(format!("{} ({count})", label(filter)))
                                .checked(filter == selected)
                                .on_click(move |_, _, cx| {
                                    let _ = entity.update(cx, |this, cx| {
                                        this.filter = filter;
                                        this.reset_listing();
                                        cx.notify();
                                    });
                                }),
                        )
                    })
            })
            .into_any_element()
    }

    fn render_missing_folder(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let retry_id = space.id.clone();
        let remove_id = space.id.clone();
        let name = space.name.clone();
        let app_state = self.app_state.clone();
        let managed = space.managed;
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_size(TYPE_BODY)
                    .text_color(rush.text)
                    .child(if space.managed {
                        "Space files are unavailable. Try again."
                    } else {
                        "Folder not found. Restore it at the saved path to access its files again."
                    }),
            )
            .when(!space.managed, |view| {
                view.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .font_family(MONO_FONT_FAMILY)
                        .text_color(rush.text_muted)
                        .child(tilde(&space.path)),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        secondary_button("spaces-retry")
                            .label("Retry")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state
                                    .update(cx, |state, cx| state.load_space_tree(&retry_id, cx));
                            })),
                    )
                    .child(
                        action_icon(
                            "spaces-remove-missing",
                            KitIcon::FolderMinus,
                            "Remove from RushDino",
                        )
                        .on_click(move |_, window, cx| {
                            confirm_remove_space(
                                app_state.clone(),
                                remove_id.clone(),
                                &name,
                                managed,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_results(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let now = chrono::Utc::now();
        let missing = self
            .app_state
            .read(cx)
            .spaces
            .tree_folder_missing(&space.id);
        let results = self
            .app_state
            .read(cx)
            .spaces
            .results
            .get(&space.id)
            .cloned()
            .unwrap_or_default();
        let items: Vec<SpaceResult> = match results {
            Load::Ready(items) => items,
            Load::Failed(err) => {
                return note(&err, rush.danger);
            }
            _ => return note("Reading results…", rush.text_subtle),
        };
        if items.is_empty() {
            return note(
                "Nothing yet. Reports, docs and artifacts bots make for you land here.",
                rush.text_subtle,
            );
        }
        let query = self.library_search.read(cx).value().to_lowercase();
        let rows = items
            .into_iter()
            .filter(|item| {
                query.is_empty()
                    || format!(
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
                    .contains(&query)
            })
            .enumerate()
            .map(|(ix, item)| {
                let mut detail = if item.summary.is_empty() {
                    item.path
                        .clone()
                        .or(item.conversation_title)
                        .unwrap_or_else(|| item.kind.label().to_owned())
                } else {
                    item.summary
                };
                if item.source_id.is_some() || item.manifest.is_some() {
                    detail = format!("Delivered version · {detail}");
                } else if item.path.is_some() {
                    detail = format!("Working file only · {detail}");
                }
                let when = crate::models::spaces::ago(&item.created_at, now);
                let who = item.bot_name.clone().unwrap_or_default();
                let meta = match (who.is_empty(), when.is_empty()) {
                    (false, false) => format!("{who} · {when}"),
                    (false, true) => who,
                    (true, _) => when,
                };
                let space_id = space.id.clone();
                let working_space_id = space_id.clone();
                let app_state = self.app_state.clone();
                let title = item.title;
                let viewer_title = title.clone();
                let path = item.path.filter(|_| !missing);
                let working_path = path.clone();
                let source = item
                    .source_id
                    .or_else(|| {
                        item.manifest
                            .as_ref()
                            .filter(|files| files.len() == 1)
                            .map(|files| files[0].source_id.clone())
                    })
                    .map(|id| format!("rushdino://source/{id}"));
                let project = item.manifest.filter(|files| files.len() != 1);
                let url = item
                    .url
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://"));
                h_flex()
                    .id(SharedString::from(format!("space-result-{ix}")))
                    .h(px(ROW_HEIGHT + 1.0))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .bg(rush.item)
                    .when(
                        source.is_some() || project.is_some() || path.is_some() || url.is_some(),
                        |s| s.cursor_pointer().hover(|s| s.bg(rush.item_raised)),
                    )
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
                                div()
                                    .truncate()
                                    .text_size(TYPE_BODY)
                                    .text_color(rush.text)
                                    .child(title),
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
                        div()
                            .min_w_0()
                            .max_w(px(140.0))
                            .truncate()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(meta),
                    )
                    .into_any_element()
            });
        v_flex()
            .gap_px()
            .rounded(RADIUS_LG)
            .overflow_hidden()
            .children(rows)
            .into_any_element()
    }

    fn render_library_search(
        &self,
        space: &FolderSpace,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let query = self.library_search.read(cx).value().to_lowercase();
        let rows: Vec<_> = match state.spaces.trees.get(&space.id) {
            Some(Load::Ready(tree)) => tree
                .entries
                .iter()
                .filter(|entry| {
                    !entry.is_folder()
                        && format!(
                            "{} {} {}",
                            entry.path,
                            entry.kind.label(),
                            entry.last_editor.as_deref().unwrap_or_default()
                        )
                        .to_lowercase()
                        .contains(&query)
                })
                .take(100)
                .map(|entry| {
                    let id = space.id.clone();
                    let path = entry.path.clone();
                    h_flex()
                        .id(SharedString::from(format!("library-search-{}", entry.path)))
                        .px_3()
                        .py_2()
                        .gap_3()
                        .bg(rush.item)
                        .cursor_pointer()
                        .hover(|row| row.bg(rush.item_raised))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.app_state
                                .update(cx, |state, cx| state.open_file_window(&id, &path, cx))
                        }))
                        .child(file_icon(kind_icon(entry.kind), false, rush))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(TYPE_BODY)
                                .child(entry.path.clone()),
                        )
                        .child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Working file"),
                        )
                        .into_any_element()
                })
                .collect(),
            _ => Vec::new(),
        };
        div()
            .id("library-search-results")
            .size_full()
            .overflow_y_scroll()
            .px(padding)
            .pb(padding)
            .child(
                v_flex()
                    .gap_3()
                    .child(section_heading("Working files", rush))
                    .when(rows.is_empty(), |v| {
                        v.child(note("No matching files.", rush.text_subtle))
                    })
                    .children(rows)
                    .child(section_heading("Deliveries and versions", rush))
                    .child(self.render_results(space, rush, cx))
                    .child(section_heading("Handoffs", rush))
                    .child(self.render_handoffs(space, rush, cx)),
            )
            .into_any_element()
    }

    fn render_handoffs(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let query = self.library_search.read(cx).value().to_lowercase();
        match state.spaces.handoffs.get(&space.id) {
            Some(Load::Ready(items)) => {
                let rows: Vec<_> = items
                    .iter()
                    .filter(|item| {
                        query.is_empty()
                            || format!("{} {} {}", item.content, item.author, item.recipient)
                                .to_lowercase()
                                .contains(&query)
                    })
                    .map(|item| {
                        let id = item.id.clone();
                        v_flex()
                            .id(SharedString::from(format!("handoff-{id}")))
                            .px_3()
                            .py_2()
                            .bg(rush.item)
                            .cursor_pointer()
                            .hover(|row| row.bg(rush.item_raised))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state.update(cx, |state, cx| {
                                    state.open_handoff_history(id.clone(), cx)
                                })
                            }))
                            .child(div().text_size(TYPE_BODY).child(item.content.clone()))
                            .child(
                                div()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(format!("{} → {}", item.author, item.recipient)),
                            )
                            .into_any_element()
                    })
                    .collect();
                if rows.is_empty() {
                    note("No matching handoffs.", rush.text_subtle)
                } else {
                    v_flex().gap_px().children(rows).into_any_element()
                }
            }
            Some(Load::Failed(error)) => note(error, rush.danger),
            _ => note("Reading handoffs…", rush.text_subtle),
        }
    }

    fn render_knowledge(
        &self,
        space: &FolderSpace,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let pages = self
            .app_state
            .read(cx)
            .spaces
            .knowledge
            .get(&space.id)
            .cloned()
            .unwrap_or_default();
        let query = self.search.read(cx).value().to_lowercase();
        let shared = self
            .app_state
            .read(cx)
            .spaces
            .shared_knowledge
            .ready()
            .cloned()
            .unwrap_or_default();
        let list = match pages {
            Load::Ready(pages) => {
                let rows: Vec<_> = pages
                    .into_iter()
                    .filter(|page| {
                        query.is_empty()
                            || format!(
                                "{} {} {} {}",
                                page.title,
                                page.path,
                                page.page_type.as_deref().unwrap_or_default(),
                                page.snippet
                            )
                            .to_lowercase()
                            .contains(&query)
                    })
                    .map(|page| {
                        let share = share_state(&shared, &page);
                        let id = space.id.clone();
                        let path = page.path.clone();
                        let revision = page.revision.clone();
                        let working_id = id.clone();
                        let working_path = path.clone();
                        let share_id = id.clone();
                        let share_path = path.clone();
                        let share_revision = revision.clone();
                        let app_state = self.app_state.clone();
                        let policy_page = page
                            .page_type
                            .as_deref()
                            .is_some_and(|kind| kind.eq_ignore_ascii_case("policy"))
                            .then(|| page.clone());
                        let policy_state = app_state.clone();
                        h_flex()
                            .id(SharedString::from(format!("knowledge-{}", page.path)))
                            .px_3()
                            .py_2()
                            .gap_3()
                            .items_center()
                            .bg(rush.item)
                            .cursor_pointer()
                            .hover(|row| row.bg(rush.item_raised))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state.update(cx, |state, cx| {
                                    state.open_knowledge_revision(
                                        id.clone(),
                                        path.clone(),
                                        revision.clone(),
                                        cx,
                                    )
                                });
                            }))
                            .context_menu(move |menu, _, _| {
                                let app_state = app_state.clone();
                                let id = working_id.clone();
                                let path = working_path.clone();
                                let sharing_state = app_state.clone();
                                let share_id = share_id.clone();
                                let share_path = share_path.clone();
                                let share_revision = share_revision.clone();
                                let verify_state = app_state.clone();
                                let verify_id = share_id.clone();
                                let verify_path = share_path.clone();
                                let verify_revision = share_revision.clone();
                                let unshare_state = app_state.clone();
                                let unshare_id = share_id.clone();
                                let unshare_path = share_path.clone();
                                let mut menu = menu;
                                if let Some(page) = policy_page.clone() {
                                    let state = policy_state.clone();
                                    menu = menu.item(PopupMenuItem::new("Manage rule").on_click(
                                        move |_, window, cx| {
                                            policies::open(state.clone(), page.clone(), window, cx);
                                        },
                                    ));
                                }
                                menu = menu.item(PopupMenuItem::new("Open working file").on_click(
                                    move |_, _, cx| {
                                        app_state.update(cx, |state, cx| {
                                            state.open_file_window(&id, &path, cx)
                                        });
                                    },
                                ));
                                // The team catalogue pins one revision: share this one, or
                                // take the page out of it.
                                let share_label = match share {
                                    ShareState::NotShared => Some("Share with team"),
                                    ShareState::SharedEarlier => Some("Share this version"),
                                    ShareState::Shared => None,
                                };
                                if let Some(label) = share_label {
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, _, cx| {
                                            sharing_state.update(cx, |state, cx| {
                                                state.share_knowledge(
                                                    share_id.clone(),
                                                    share_path.clone(),
                                                    share_revision.clone(),
                                                    cx,
                                                )
                                            });
                                        },
                                    ));
                                }
                                if share != ShareState::NotShared {
                                    menu = menu.item(PopupMenuItem::new("Stop sharing").on_click(
                                        move |_, _, cx| {
                                            unshare_state.update(cx, |state, cx| {
                                                state.unshare_knowledge(
                                                    unshare_id.clone(),
                                                    unshare_path.clone(),
                                                    cx,
                                                )
                                            });
                                        },
                                    ));
                                }
                                menu.item(PopupMenuItem::new("Verify revision").on_click(
                                    move |_, _, cx| {
                                        verify_state.update(cx, |state, cx| {
                                            state.verify_knowledge(
                                                verify_id.clone(),
                                                verify_path.clone(),
                                                verify_revision.clone(),
                                                cx,
                                            )
                                        });
                                    },
                                ))
                            })
                            .child(file_icon(KitIcon::FileText, false, rush))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_BODY)
                                            .text_color(rush.text)
                                            .child(page.title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .child(
                                                [
                                                    Some(page.path.as_str()),
                                                    share.label(),
                                                    page.page_type.as_deref(),
                                                    page.status.as_deref(),
                                                    page.reviewed_at.as_deref().map(|_| "Verified"),
                                                    page.stale.then_some("Review overdue"),
                                                    page.superseded_by
                                                        .as_deref()
                                                        .map(|_| "Superseded"),
                                                ]
                                                .into_iter()
                                                .flatten()
                                                .collect::<Vec<_>>()
                                                .join(" · "),
                                            ),
                                    ),
                            )
                            .into_any_element()
                    })
                    .collect();
                if rows.is_empty() {
                    note("No matching Knowledge pages.", rush.text_subtle)
                } else {
                    v_flex().gap_px().children(rows).into_any_element()
                }
            }
            Load::Failed(err) => note(&err, rush.danger),
            _ => note("Reading Knowledge…", rush.text_subtle),
        };
        let space_id = space.id.clone();
        let export_id = space.id.clone();
        let history_id = space.id.clone();
        let error = self.app_state.read(cx).spaces.action_error.clone();
        let notice = self.app_state.read(cx).spaces.action_notice.clone();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px(padding)
                    .pt(padding)
                    .pb_4()
                    .gap_3()
                    .child(section_heading("Knowledge", rush))
                    .child(Input::new(&self.search))
                    .child(
                        secondary_button("knowledge-import")
                            .label("Import bundle")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let choice = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("Import Knowledge bundle".into()),
                                });
                                let state = this.app_state.clone();
                                cx.spawn_in(window, async move |_, cx| {
                                    if let Ok(Ok(Some(paths))) = choice.await
                                        && let Some(path) = paths.into_iter().next()
                                    {
                                        state.update(cx, |state, cx| {
                                            state.import_knowledge_bundle(path, cx)
                                        });
                                    }
                                })
                                .detach();
                            })),
                    )
                    .child(
                        secondary_button("knowledge-export")
                            .label("Export bundle")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
                                let choice = cx.prompt_for_new_path(&dir, Some("Knowledge.zip"));
                                let state = this.app_state.clone();
                                let id = export_id.clone();
                                cx.spawn_in(window, async move |_, cx| {
                                    if let Ok(Ok(Some(path))) = choice.await {
                                        state.update(cx, |state, cx| {
                                            state.export_knowledge_bundle(id, path, cx)
                                        });
                                    }
                                })
                                .detach();
                            })),
                    )
                    .child(
                        secondary_button("knowledge-history")
                            .label(if self.release_history {
                                "Pages"
                            } else {
                                "Releases"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.release_history = !this.release_history;
                                if this.release_history {
                                    this.app_state.update(cx, |state, cx| {
                                        state.load_releases(history_id.clone(), cx)
                                    });
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        secondary_button("knowledge-new")
                            .label("New page")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.knowledge_authoring = !this.knowledge_authoring;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.knowledge_authoring, |page| {
                page.child(
                    v_flex()
                        .px(padding)
                        .pb_4()
                        .gap_2()
                        .child(Input::new(&self.knowledge_title))
                        .child(Input::new(&self.knowledge_path))
                        .child(
                            secondary_button("knowledge-create")
                                .label("Create page")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let title = this.knowledge_title.read(cx).value().to_string();
                                    let path = this.knowledge_path.read(cx).value().to_string();
                                    this.app_state.update(cx, |state, cx| {
                                        state.create_knowledge(space_id.clone(), path, title, cx)
                                    });
                                })),
                        ),
                )
            })
            .when_some(error, |page, error| {
                page.child(
                    div()
                        .px(padding)
                        .pb_3()
                        .text_color(rush.danger)
                        .child(error),
                )
            })
            .when_some(notice, |page, notice| {
                page.child(
                    div()
                        .px(padding)
                        .pb_3()
                        .text_color(rush.text_subtle)
                        .child(notice),
                )
            })
            .child(
                div()
                    .id("knowledge-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(padding)
                    .pb(padding)
                    .child(if self.release_history {
                        self.render_releases(&space.id, rush, cx)
                    } else {
                        v_flex()
                            .gap_4()
                            .children(promotions::render(self, &space.id, rush, cx))
                            .child(list)
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_presence(
        &self,
        space: &FolderSpace,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let presence = state
            .spaces
            .presence
            .get(&space.id)
            .cloned()
            .unwrap_or_default();
        let missing = state.spaces.tree_folder_missing(&space.id);
        let agents = state.agents.clone();
        if presence.is_empty() {
            return note("No bot is working here now.", rush.text_subtle);
        }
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
            let path = p.path.clone().filter(|_| !missing);
            h_flex()
                .id(SharedString::from(format!("space-presence-{ix}")))
                .h(px(ROW_HEIGHT + 1.0))
                .px_3()
                .gap_3()
                .items_center()
                .bg(rush.item)
                .when(path.is_some(), |s| {
                    s.cursor_pointer().hover(|s| s.bg(rush.item_raised))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &path {
                        this.app_state
                            .update(cx, |state, cx| state.open_file_window(&space_id, path, cx));
                    }
                }))
                .child(render_bot_avatar(agent, &p.bot_id, 22.0, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(TYPE_BODY)
                                .text_color(rush.text)
                                .child(name),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(presence_line(&p)),
                        ),
                )
                .when(p.path.is_some(), |s| {
                    s.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent))
                })
                .into_any_element()
        });
        v_flex()
            .gap_px()
            .rounded(RADIUS_LG)
            .overflow_hidden()
            .children(rows.collect::<Vec<_>>())
            .into_any_element()
    }
}

fn display_local_path(path: &str) -> String {
    if path == "@local" {
        "This computer".into()
    } else if let Some(rest) = path.strip_prefix("@local/") {
        format!("This computer/{rest}")
    } else {
        path.to_owned()
    }
}

fn linked_here(state: &AppState, id: &str) -> bool {
    state
        .spaces
        .trees
        .get(id)
        .and_then(Load::ready)
        .is_some_and(|t| {
            t.entries
                .iter()
                .any(|e| e.path == "@local" && e.local_available)
        })
}

// Apply only to loose documents. A selected directory always travels as a unit.
fn standalone_text(name: &str) -> bool {
    let name = crate::models::spaces::file_name(name).to_ascii_lowercase();
    !name.starts_with('.')
        && !name.starts_with("readme.")
        && matches!(
            name.rsplit_once('.'),
            Some((_, "txt" | "md" | "markdown" | "mdx"))
        )
}

fn confirm_import(
    app_state: Entity<AppState>,
    id: String,
    parent: String,
    sources: Vec<String>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if sources.is_empty() {
        return;
    }
    let linked = linked_here(app_state.read(cx), &id);
    let in_local = parent == "@local" || parent.starts_with("@local/");
    let inspect = sources.clone();
    let summary = cx.background_executor().spawn(async move {
        let mut bytes = Some(0_u64);
        let mut text = true;
        for source in inspect {
            match std::fs::symlink_metadata(&source) {
                Ok(meta) if meta.is_file() => {
                    bytes = bytes.and_then(|n| n.checked_add(meta.len()));
                    text &= standalone_text(&source);
                }
                _ => {
                    bytes = None;
                    text = false;
                }
            }
        }
        (bytes, text)
    });
    window.spawn(cx,async move|cx|{
        let (bytes,text)=summary.await;
        let prefer_local=in_local || (parent.is_empty() && !text);
        let count=sources.len();
        let size=bytes.map(|n|format!(" · {}",crate::models::spaces::human_size(n))).unwrap_or_else(||" · includes folders or unavailable items".into());
        let title=format!("Add {count} selected item{}{}?",if count==1{""}else{"s"},size);
        let choice=parent.is_empty() && linked;
        let buttons:&[&str]=match (choice,prefer_local){
            (true,true)=>&["Copy to this computer","Upload to server","Cancel"],
            (true,false)=>&["Upload to server","Copy to this computer","Cancel"],
            (false,true) if !in_local=>&["Cancel","Upload to server"],
            (false,true)=>&["Copy to this computer","Cancel"],
            _=>&["Upload to server","Cancel"]
        };
        let message=if in_local{"Only names and metadata are shared with the server."}
            else if prefer_local && !linked{"Link a folder to keep these files on this computer. Uploading sends their contents to the server."}
            else{"Uploading sends file contents to the server. Originals stay on this computer."};
        let Ok(answer)=cx.update(|window,cx|window.prompt(gpui::PromptLevel::Info,&title,Some(message),buttons,cx)) else{return};
        let Ok(index)=answer.await else{return};
        let destination=match buttons.get(index).copied(){
            Some("Copy to this computer") if !in_local=>"@local".to_owned(),
            Some("Copy to this computer"|"Upload to server")=>parent,
            _=>return
        };
        app_state.update(cx,|state,cx|state.space_import(&id,destination,sources,cx));
    }).detach();
}

fn confirm_remove_space(
    app_state: Entity<AppState>,
    id: String,
    name: &str,
    managed: bool,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let answer = window.prompt(
        gpui::PromptLevel::Warning,
        &format!("Remove {name} from RushDino?"),
        Some(if managed { "Saved Results are removed, bots working in it stop, and its file windows close." } else { "The folder and its files stay on disk. Saved Results are removed, bots working in it stop, and its file windows close." }),
        &["Remove", "Cancel"],
        cx,
    );
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            app_state.update(cx, |state, cx| state.remove_space(id, cx));
        }
    })
    .detach();
}

fn section_heading(text: &'static str, rush: RushTheme) -> AnyElement {
    crate::theme::section_heading(div())
        .text_color(rush.text)
        .child(text)
        .into_any_element()
}

fn note(text: &str, color: gpui::Hsla) -> AnyElement {
    div()
        .px_0p5()
        .py_2()
        .text_size(TYPE_SECONDARY)
        .text_color(color)
        .child(text.to_owned())
        .into_any_element()
}

/// File and folder icons use the same quiet visual treatment as list rows.
fn file_icon(icon: KitIcon, folder: bool, rush: RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(px(15.0)).text_color(if folder {
            rush.accent_text
        } else {
            rush.icon
        }))
        .into_any_element()
}

/// What a bot at work in a file is doing, by the file's kind: "Designer is drawing".
fn working_verb(kind: crate::models::spaces::FileKind) -> &'static str {
    use crate::models::spaces::FileKind;
    match kind {
        FileKind::Canvas => "drawing",
        FileKind::Video => "editing",
        FileKind::Song | FileKind::Doc | FileKind::Text => "writing",
        _ => "working",
    }
}

/// `/Users/me/Code/x` as `~/Code/x`.
fn tilde(path: &str) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home.to_str()?).map(str::to_owned)) {
        Some(rest) => format!("~{rest}"),
        None => path.to_owned(),
    }
}

impl Render for SpacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let padding = crate::theme::page_content_padding(window);
        let state = self.app_state.read(cx);
        let collapsed = state.page_sidebars.is_collapsed(NavSection::Spaces);
        let space = state.spaces.selected_space().cloned();
        let show_actions = space.is_none() && !state.spaces.list.is_empty();
        let notch = vec![
            sidebar_toggle("spaces-show-sidebar", true).into_any_element(),
            self.search_button("spaces-notch-search", cx),
        ];
        let header_inset = if collapsed {
            notch_width_for(notch.len(), window.is_fullscreen()) + px(28.0)
        } else {
            padding
        };
        let title = space
            .as_ref()
            .map(|s| s.name.as_str())
            .unwrap_or("Spaces")
            .to_owned();
        let header = window_drag(h_flex().id("spaces-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .pl(header_inset)
            .pr(padding)
            .child(
                crate::theme::toolbar_title(div())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text)
                    .child(title),
            )
            .when_some(space.as_ref(), |row, space| {
                let id = space.id.clone();
                // Dreaming's proposals waiting for review show as a count on the button.
                let pending = self
                    .app_state
                    .read(cx)
                    .spaces
                    .knowledge_promotions
                    .ready()
                    .map_or(0, |items| pending_promotions(items, &space.id));
                let knowledge_label = if pending > 0 {
                    format!("Knowledge · {pending}")
                } else {
                    "Knowledge".to_owned()
                };
                row.when(!self.knowledge_open, |row| {
                    row.child(Input::new(&self.library_search))
                })
                .child(
                    secondary_button("space-library-tab")
                        .label("Library")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.knowledge_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    secondary_button("space-knowledge-tab")
                        .label(knowledge_label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.knowledge_open = true;
                            this.release_history = false;
                            this.app_state.update(cx, |state, cx| {
                                state.load_space_knowledge(&id, cx);
                                state.load_shared_knowledge(cx);
                                state.load_knowledge_promotions(cx);
                            });
                            cx.notify();
                        })),
                )
            })
            .when(show_actions, |row| {
                row.child(
                    header_icon_button("overview-refresh", KitIcon::RotateCw, "Refresh spaces")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.app_state
                                .update(cx, |state, cx| state.refresh_spaces(cx));
                        })),
                )
                .when(self.new_space.is_none(), |row| {
                    row.child(
                        action_icon(
                            "overview-link-existing",
                            KitIcon::FolderSymlink,
                            "Link existing folder",
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx))),
                    )
                })
                .child(
                    primary_button("overview-add-folder")
                        .icon(Icon::new(KitIcon::Plus).size(px(14.0)))
                        .label("New Space")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.start_new_space(window, cx)),
                        ),
                )
            });
        let body = match space {
            Some(space) if self.knowledge_open => self.render_knowledge(&space, padding, rush, cx),
            Some(space) if !self.library_search.read(cx).value().trim().is_empty() => {
                self.render_library_search(&space, padding, rush, cx)
            }
            Some(space) => self.render_folder(&space, padding, rush, cx),
            None => self.render_overview(padding, rush, cx),
        };
        let content = v_flex()
            .size_full()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element();
        div()
            .id("spaces")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(collapsible_page(
                "spaces-notch",
                collapsed,
                || self.render_sidebar(rush, window, cx),
                notch,
                content,
                rush,
                window,
            ))
    }
}

#[cfg(test)]
mod placement_tests {
    #[test]
    fn loose_text_defaults_to_server_and_project_assets_stay_local() {
        for name in ["Script.md", "notes.TXT", "brief.markdown"] {
            assert!(super::standalone_text(name));
        }
        for name in [
            "repo/README.md",
            "Design.canvas",
            "Title.svg",
            "Cut.rdvideo",
            "Interview.mov",
            "file.csv",
            "song.song",
            "Budget.xlsx",
            "file.pdf",
            "project.json",
            "file.zip",
            "script.py",
            ".env",
            "unknown",
        ] {
            assert!(!super::standalone_text(name));
        }
    }
}
