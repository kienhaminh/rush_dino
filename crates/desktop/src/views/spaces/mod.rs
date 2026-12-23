//! Browse the personal folder on this computer.

mod file;
mod folder_browser;
mod load;
mod panel;
mod trail;

pub(crate) use trail::{TRAIL_PAD_X, open_step, trail};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, ExternalPaths, FocusHandle,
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

use crate::models::spaces::{
    FileFilter, FolderSpace, Load, NewFileKind, SpacePresence, SyncStatus, TreeError,
    presence_line, valid_entry_name,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, header_icon_button, row_start, window_drag};
use crate::state::{AppState, NavSection};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, RADIUS_PILL, RushTheme, SmoothHoverExt as _, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY, field_control, menu_button, primary_button, secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::composer::kind_icon;
use crate::views::file_page::{FilePage, FilePlace, FileRequest, Leave, LeaveNow};

const MY_SPACE: &str = "My Space";
const ROOT: &str = "";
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
    library_search: Entity<InputState>,
    target_folder: String,
    new_entry: Option<NewEntryDraft>,
    folder_scroll: gpui::ScrollHandle,
    panel_scroll: gpui::ScrollHandle,
    folder_limit: usize,
    file_limit: usize,
    focus_handle: FocusHandle,
    /// The open file's page, in place of the folder. It stays while another section shows, with
    /// its unsaved edits.
    file: Option<(Entity<FilePage>, Subscription)>,
    /// My Space was the section on screen at the last change of state.
    on_screen: bool,
    _subscriptions: Vec<Subscription>,
}

impl SpacesView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search My Space"));
        let library_search_sub = cx.subscribe(&library_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let state_sub = cx.observe_in(&app_state, window, |this, state, window, cx| {
            this.take_file_request(window, cx);
            if state.read(cx).active_section == NavSection::Spaces {
                cx.notify();
            } else if this.on_screen
                && let Some((file, _)) = &this.file
            {
                file.update(cx, |file, cx| file.hidden(cx));
            }
            this.on_screen = state.read(cx).active_section == NavSection::Spaces;
        });
        let mut this = Self {
            app_state,
            filter: FileFilter::All,
            library_search,
            target_folder: ROOT.into(),
            new_entry: None,
            folder_scroll: gpui::ScrollHandle::new(),
            panel_scroll: gpui::ScrollHandle::new(),
            folder_limit: folder_browser::FOLDER_PAGE,
            file_limit: folder_browser::FILE_PAGE,
            focus_handle: cx.focus_handle(),
            file: None,
            on_screen: true,
            _subscriptions: vec![state_sub, library_search_sub],
        };
        this.take_file_request(window, cx);
        this
    }

    fn selected(&self, cx: &gpui::App) -> Option<FolderSpace> {
        self.app_state.read(cx).spaces.current_folder().cloned()
    }

    fn target_available(&self, space_id: &str, cx: &gpui::App) -> bool {
        self.app_state
            .read(cx)
            .spaces
            .trees
            .get(space_id)
            .and_then(Load::ready)
            .and_then(|tree| tree.entries.iter().find(|entry| entry.path == ROOT))
            .is_some_and(|entry| entry.local_available && !entry.needs_relink)
    }

    fn copy_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else {
            return;
        };
        if !self.target_available(&space.id, cx) {
            return;
        }
        let parent = self.target_folder.clone();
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

    fn start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_new_entry(false, window, cx);
    }

    fn cancel_new_entry(&mut self, cx: &mut Context<Self>) {
        if self.new_entry.take().is_some() {
            cx.notify();
        }
    }

    fn start_new_entry(&mut self, is_file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else {
            return;
        };
        if !self.target_available(&space.id, cx) {
            return;
        }
        let parent = self.target_folder.clone();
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
                InputEvent::Blur => this.cancel_new_entry(cx),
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
        self.target_folder = parent.clone();
        self.filter = FileFilter::All;
        self.reset_listing();
        let name = crate::models::spaces::file_name(&path).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_new_entry(cx),
                InputEvent::Blur => this.cancel_new_entry(cx),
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
        let Some(name) = trimmed_entry_name(draft.input.read(cx).value().as_ref()) else {
            cx.notify();
            return;
        };
        if valid_entry_name(&name) {
            self.app_state.update(cx, |state, cx| {
                if let Some(path) = draft.rename_from {
                    let target = crate::models::spaces::join_path(&draft.parent, &name);
                    if path != target {
                        state.space_rename_local(&draft.space_id, path, target, cx);
                    }
                } else if draft.is_file {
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
        let parent = self.target_folder.clone();
        self.app_state.update(cx, |state, cx| {
            state.space_new_file(&space.id, parent, kind, cx)
        });
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if ks.key == "escape" && self.new_entry.is_some() {
            self.cancel_new_entry(cx);
            cx.stop_propagation();
            return;
        }
        if !self.library_search.read(cx).value().trim().is_empty() {
            return;
        }
        if ks.modifiers.platform
            && ks.key == "up"
            && self.new_entry.is_none()
            && self.target_folder != ROOT
        {
            let parent = crate::models::spaces::parent_path(&self.target_folder).to_owned();
            self.browse(&parent, cx);
            cx.stop_propagation();
        } else if ks.modifiers.platform && ks.modifiers.shift && ks.key == "n" {
            self.start_new_folder(window, cx);
            cx.stop_propagation();
        } else if ks.modifiers.platform && !ks.modifiers.shift && ks.key == "o" {
            self.copy_files(window, cx);
            cx.stop_propagation();
        }
    }

    fn render_new_menu(&self, cx: &Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let header = format!("New in {}", display_local_path(&self.target_folder));
        let item = |label: &'static str, icon: KitIcon, shortcut: &'static str| {
            PopupMenuItem::element(move |_, cx| {
                let rush = *cx.rush_theme();
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(icon)
                            .size(crate::theme::ICON_MD)
                            .text_color(rush.icon),
                    )
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(shortcut),
                    )
            })
        };
        primary_button("spaces-new")
            .icon(Icon::new(KitIcon::Plus).size(crate::theme::ICON_MD))
            .label("New")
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
                        item("Slides", KitIcon::Presentation, "")
                            .on_click(on(|this, _, cx| this.new_file(NewFileKind::Slides, cx))),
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
                        item("Copy files here…", KitIcon::Upload, "⌘O")
                            .on_click(on(|this, window, cx| this.copy_files(window, cx))),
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
        menu_button("spaces-file-filter", label(selected), cx.rush_theme())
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

    /// Recovery banner for space list or background sync errors.
    fn sync_recovery_banner(
        &self,
        sync_issue: Option<(&str, bool)>,
        padding: gpui::Pixels,
        rush: &RushTheme,
        cx: &Context<Self>,
    ) -> Option<gpui::Div> {
        let (message, needs_relink) = sync_issue?;
        let row = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().child(crate::theme::error_line(
                &crate::theme::plain_reason(message),
                rush,
            )))
            .when(needs_relink, |row| {
                row.child(
                    secondary_button("spaces-list-relink")
                        .label("Reconnect My Space")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.app_state
                                .update(cx, |state, cx| state.relink_personal_space(cx));
                        })),
                )
            })
            .child(
                crate::theme::retry_button("spaces-list-retry").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.app_state
                            .update(cx, |state, cx| state.refresh_spaces(cx));
                    },
                )),
            );
        Some(div().flex_shrink_0().px(padding).pt_2().child(row))
    }

    fn unavailable(&self, reason: &str, rush: &RushTheme, cx: &Context<Self>) -> gpui::Div {
        let actions = h_flex()
            .gap_2()
            .child(
                secondary_button("spaces-relink")
                    .label("Reconnect My Space")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_state
                            .update(cx, |state, cx| state.relink_personal_space(cx));
                    })),
            )
            .child(
                crate::theme::retry_button("spaces-retry").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.app_state
                            .update(cx, |state, cx| state.refresh_spaces(cx));
                    },
                )),
            )
            .into_any_element();
        crate::theme::notice(
            "My Space is unavailable",
            crate::theme::plain_reason(reason),
            Some(actions),
            rush,
        )
    }

    /// The Library search: matching files and folders of the open Space.
    fn render_library_search(
        &self,
        space: &FolderSpace,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let query = self.library_search.read(cx).value().trim().to_lowercase();
        let now = chrono::Utc::now();
        let matches = state.spaces.search(&query, 100);
        let rows: Vec<_> = matches
            .files
            .into_iter()
            .filter(|(s, _)| s.id == space.id)
            .map(|(_, entry)| {
                let id = space.id.clone();
                let path = entry.path.clone();
                let folder = entry.parent();
                let is_folder = entry.is_folder();
                let when = entry
                    .modified_at
                    .as_deref()
                    .map(|t| crate::models::spaces::ago(t, now))
                    .unwrap_or_default();
                h_flex()
                    .id(SharedString::from(format!("library-search-{}", entry.path)))
                    .rounded(crate::theme::RADIUS_SM)
                    .w_full()
                    .h(crate::theme::LIST_ROW_HEIGHT)
                    .px(px(folder_browser::ROW_PAD_X))
                    .gap_3()
                    .items_center()
                    .cursor_pointer()
                    .smooth()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if is_folder {
                            this.library_search
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            this.browse(&path, cx);
                            return;
                        }
                        this.app_state
                            .update(cx, |state, cx| state.open_file(&id, &path, cx))
                    }))
                    .child(file_icon(kind_icon(entry.kind), is_folder, rush))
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
                                    .child(entry.name().to_owned()),
                            )
                            .when(!folder.is_empty(), |row| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_subtle)
                                        .child(display_local_path(folder)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(when),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .id("library-search-results")
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(840.0))
                    .px(padding)
                    .pt_2()
                    .pb(padding)
                    .gap_6()
                    .when(matches.partial, |v| {
                        v.child(note(
                            "Some files may be missing from these results.",
                            rush.text_subtle,
                        ))
                    })
                    .when(matches.file_count > rows.len(), |v| {
                        v.child(note(
                            &format!("Showing {} of {} matches.", rows.len(), matches.file_count),
                            rush.text_subtle,
                        ))
                    })
                    .when(rows.is_empty() && !matches.partial, |v| {
                        v.child(note(
                            "Nothing in this Space matches. Try another word.",
                            rush.text_subtle,
                        ))
                    })
                    .when(!rows.is_empty(), |v| {
                        v.child(
                            v_flex()
                                .gap(px(SECTION_GAP))
                                .child(
                                    crate::theme::section_label("Files and folders", &rush)
                                        .px(px(2.0)),
                                )
                                .child(v_flex().w_full().gap_0p5().children(rows)),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn trimmed_entry_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn display_local_path(path: &str) -> String {
    if path.is_empty() {
        MY_SPACE.into()
    } else {
        format!("{MY_SPACE}/{path}")
    }
}

fn open_in_finder(app: &Entity<AppState>, folder: &str, cx: &mut gpui::App) {
    app.update(cx, |state, cx| {
        let Some(api) = state.api.as_ref() else {
            return;
        };
        state.spaces.action_error = api
            .local_space_path(FolderSpace::PERSONAL_ID, folder)
            .map_err(|err| err.message)
            .and_then(|path| open::that(path).map_err(|err| err.to_string()))
            .err();
        cx.notify();
    });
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
    let count = sources.len();
    let title = format!(
        "Copy {count} item{} to {}?",
        if count == 1 { "" } else { "s" },
        display_local_path(&parent)
    );
    let answer = window.prompt(
        gpui::PromptLevel::Info,
        &title,
        Some("Originals stay in place."),
        &["Copy", "Cancel"],
        cx,
    );
    let api = app_state.read(cx).api.clone();
    window
        .spawn(cx, async move |cx| {
            if answer.await == Ok(0) {
                app_state.update(cx, |state, cx| {
                    if let (Some(old), Some(current)) = (&api, &state.api)
                        && std::sync::Arc::ptr_eq(old, current)
                    {
                        state.space_import(&id, parent, sources, cx);
                    }
                });
            }
        })
        .detach();
}

fn note(text: &str, color: gpui::Hsla) -> AnyElement {
    div()
        .px_0p5()
        .py_2()
        .type_size(TYPE_SECONDARY)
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
        .child(
            Icon::new(icon)
                .size(crate::theme::ICON_MD)
                .text_color(if folder { rush.accent_text } else { rush.icon }),
        )
        .into_any_element()
}

/// Rows the file list shows as skeletons before the folder's first answer.
const SKELETON_FILE_ROWS: usize = 5;

/// The file list before the folder's first answer: one-line rows shaped like the files'
/// (the icon and the name), so the listing lands in their places.
fn skeleton_files(rush: &RushTheme, cx: &gpui::App) -> AnyElement {
    v_flex()
        .w_full()
        .children((0..SKELETON_FILE_ROWS).map(|n| {
            crate::theme::skeleton_row(
                "spaces-file-skeleton",
                n,
                Some(px(16.0)),
                TYPE_BODY,
                None,
                rush,
                cx,
            )
            .h(crate::theme::LIST_ROW_HEIGHT)
            .px(px(folder_browser::ROW_PAD_X + 2.0))
            .gap_3()
        }))
        .into_any_element()
}

/// What a bot at work in a file is doing, by the file's kind: "Designer is drawing".
fn working_verb(kind: crate::models::spaces::FileKind) -> &'static str {
    use crate::models::spaces::FileKind;
    match kind {
        FileKind::Canvas | FileKind::Slides => "drawing",
        FileKind::Video => "editing",
        FileKind::Song | FileKind::Doc | FileKind::Text => "writing",
        _ => "working",
    }
}

impl Render for SpacesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if let Some((file, _)) = &self.file {
            return div()
                .id("spaces")
                .size_full()
                .child(crate::shell::work_area(
                    file.clone().into_any_element(),
                    rush,
                    self.app_state.read(cx),
                    window,
                ))
                .into_any_element();
        }
        let padding = crate::theme::page_content_padding(window);
        let state = self.app_state.read(cx);
        let space = self.selected(cx);
        let stale_list_error = space.as_ref().and_then(|_| state.spaces.list_error.clone());
        let sync_status = state.spaces.sync_status.clone();
        let search_available = space
            .as_ref()
            .is_some_and(|s| self.target_available(&s.id, cx));
        let work = f32::from(window.viewport_size().width)
            - f32::from(crate::shell::app_sidebar_width(state));
        let body = match space.as_ref() {
            Some(space)
                if self.target_available(&space.id, cx)
                    && !self.library_search.read(cx).value().trim().is_empty() =>
            {
                self.render_library_search(space, padding, rush, cx)
            }
            Some(space) => self.render_folder(space, padding, work, rush, cx),
            None => match &state.spaces.list_error {
                Some(err) => self
                    .unavailable(err, &rush, cx)
                    .p(padding)
                    .into_any_element(),
                None if state.spaces.loaded => self
                    .unavailable("The server didn't return your personal folder.", &rush, cx)
                    .p(padding)
                    .into_any_element(),
                // The personal folder's shape while the server is on its way.
                None if state.awaiting_first_answer(state.spaces.loaded) => v_flex()
                    .px(padding)
                    .pt_2()
                    .gap(px(SECTION_GAP))
                    .child(
                        h_flex()
                            .min_h(px(28.0))
                            .items_center()
                            .px(px(2.0))
                            .child(crate::theme::section_label("Files", &rush)),
                    )
                    .child(skeleton_files(&rush, cx))
                    .into_any_element(),
                None => crate::theme::loading_line("Opening My Space…", &rush)
                    .size_full()
                    .justify_center()
                    .into_any_element(),
            },
        };
        let header = window_drag(h_flex().id("spaces-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .pl(row_start(
                padding - px(TRAIL_PAD_X),
                self.app_state.read(cx),
                window,
            ))
            .pr(padding)
            .child(self.location(
                if self.library_search.read(cx).value().trim().is_empty() {
                    &self.target_folder
                } else {
                    ROOT
                },
                rush,
                cx,
            ))
            .when(search_available, |row| {
                row.child(
                    div().w(px(220.0)).flex_shrink_0().child(
                        field_control(Input::new(&self.library_search))
                            .cleanable(true)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size(crate::theme::ICON_MD)
                                    .text_color(rush.icon),
                            ),
                    ),
                )
            })
            .child(
                header_icon_button("spaces-refresh", KitIcon::RotateCw, "Refresh My Space")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_state
                            .update(cx, |state, cx| state.refresh_spaces(cx));
                    })),
            )
            .when(self.target_available(FolderSpace::PERSONAL_ID, cx), |row| {
                row.child(
                    header_icon_button("spaces-finder", KitIcon::FolderOpen, "Open in Finder")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let path = if this.library_search.read(cx).value().trim().is_empty() {
                                &this.target_folder
                            } else {
                                ROOT
                            };
                            open_in_finder(&this.app_state, path, cx);
                        })),
                )
            });
        let sync_issue = match &sync_status {
            SyncStatus::NeedsRelink { reason } => Some((reason.as_str(), true)),
            SyncStatus::Error { message } => Some((message.as_str(), false)),
            _ => stale_list_error.as_deref().map(|err| (err, true)),
        };
        let content = v_flex()
            .size_full()
            .child(header)
            .children(self.sync_recovery_banner(sync_issue, padding, &rush, cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element();
        div()
            .id("spaces")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(crate::shell::work_area(
                content,
                rush,
                self.app_state.read(cx),
                window,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimmed_entry_name_strips_outer_whitespace_and_drops_blanks() {
        assert_eq!(trimmed_entry_name(""), None);
        assert_eq!(trimmed_entry_name("   \t\n  "), None);
        assert_eq!(
            trimmed_entry_name("  Quarterly plan.md  "),
            Some("Quarterly plan.md".into())
        );
    }
}
