//! Spaces opens on the folder overview. Each selected folder shows its files, saved Results
//! and active bots.

mod folder_browser;
mod load;
mod overview;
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
    FileFilter, FolderSpace, Load, NewFileKind, SpacePresence, SpaceResult, TreeError,
    presence_line, valid_entry_name,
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
    input: Entity<InputState>,
    _subscription: Subscription,
}

pub struct SpacesView {
    app_state: Entity<AppState>,
    filter: FileFilter,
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
            _subscriptions: vec![state_sub, search_sub],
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
                app_state.update(cx, |state, cx| {
                    state.space_import(&space.id, parent, sources, cx)
                });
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
                if draft.is_file {
                    state.space_new_named_file(
                        &draft.space_id,
                        draft.parent,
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
        let parent = self.target(&space.id);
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
        let header = if target.is_empty() {
            format!("New in {}", space.name)
        } else {
            format!("New in {target}/")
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
                        item("Song", KitIcon::Music, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Song, cx))),
                    )
                    .item(
                        item("Doc", KitIcon::FileText, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Doc, cx))),
                    )
                    .separator()
                    .item(
                        item("Upload files…", KitIcon::Upload, "⌘O")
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
        let rows = items.into_iter().enumerate().map(|(ix, item)| {
            let detail = if item.summary.is_empty() {
                item.path
                    .clone()
                    .or(item.conversation_title)
                    .unwrap_or_else(|| item.kind.label().to_owned())
            } else {
                item.summary
            };
            let when = crate::models::spaces::ago(&item.created_at, now);
            let who = item.bot_name.clone().unwrap_or_default();
            let meta = match (who.is_empty(), when.is_empty()) {
                (false, false) => format!("{who} · {when}"),
                (false, true) => who,
                (true, _) => when,
            };
            let space_id = space.id.clone();
            let title = item.title;
            let path = item.path.filter(|_| !missing);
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
                .when(path.is_some() || url.is_some(), |s| {
                    s.cursor_pointer().hover(|s| s.bg(rush.item_raised))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &path {
                        this.app_state
                            .update(cx, |state, cx| state.open_file_window(&space_id, path, cx));
                    } else if let Some(url) = &url {
                        let _ = open::that(url);
                    }
                }))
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
