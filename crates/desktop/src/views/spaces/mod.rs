//! The Spaces section (RushDino Mock, Space-Folder and Space-Folder-New): the Spaces on the left;
//! the open Space's folder tree with its New menu and inline new-folder row, the results bots
//! saved into it, and who is here. Each file opens its own window.

mod load;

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
    FileFilter, FolderSpace, Load, NewFileKind, SpacePresence, SpaceResult, TreeRow, entry_detail,
    entry_meta, filter_count, presence_line, valid_entry_name, visible_rows,
};
use crate::shell::page_sidebar::{header_icon_button, sidebar_header_with};
use crate::shell::window_drag;
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, PAGE_SIDEBAR_WIDTH, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM,
    RushTheme, TYPE_BODY, TYPE_HEADING, TYPE_MICRO, TYPE_SECONDARY, field_control, primary_button,
    secondary_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::composer::kind_icon;

const PAGE_PAD_X: f32 = 28.0;
const ROW_HEIGHT: f32 = 47.0;
/// Space between a column label and its list.
const SECTION_GAP: f32 = 6.0;

/// The inline row that names a new folder.
struct NewFolderDraft {
    space_id: String,
    parent: String,
    input: Entity<InputState>,
}

pub struct SpacesView {
    app_state: Entity<AppState>,
    /// Open folders, by `spaceId/path`.
    expanded: HashSet<String>,
    filter: FileFilter,
    /// The folder New and Add files act in: the folder last opened, else the Space root.
    target_folder: Option<(String, String)>,
    new_folder: Option<NewFolderDraft>,
    search: Option<Entity<InputState>>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl SpacesView {
    pub fn new(app_state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state_sub = cx.observe(&app_state, |_, state, cx| {
            if state.read(cx).active_section == NavSection::Spaces {
                cx.notify();
            }
        });
        Self {
            app_state,
            expanded: HashSet::new(),
            filter: FileFilter::All,
            target_folder: None,
            new_folder: None,
            search: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: vec![state_sub],
        }
    }

    fn selected(&self, cx: &gpui::App) -> Option<FolderSpace> {
        self.app_state.read(cx).spaces.selected_space().cloned()
    }

    /// The folder New and Add files act in, for the open Space.
    fn target(&self, space_id: &str) -> String {
        match &self.target_folder {
            Some((id, path)) if id == space_id => path.clone(),
            _ => String::new(),
        }
    }

    fn add_space(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let Some(space) = self.selected(cx) else { return };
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
                let sources = paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
                app_state.update(cx, |state, cx| state.space_import(&space.id, parent, sources, cx));
            }
        })
        .detach();
    }

    fn start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else { return };
        let parent = self.target(&space.id);
        if !parent.is_empty() {
            self.expanded.insert(format!("{}/{parent}", space.id));
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_new_folder(cx),
            InputEvent::Blur => this.commit_new_folder(cx),
            _ => {}
        });
        self._subscriptions.push(sub);
        self.new_folder = Some(NewFolderDraft { space_id: space.id, parent, input });
        cx.notify();
    }

    fn commit_new_folder(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.new_folder.take() else { return };
        let name = draft.input.read(cx).value().trim().to_owned();
        if valid_entry_name(&name) {
            self.app_state.update(cx, |state, cx| state.space_new_folder(&draft.space_id, draft.parent, name, cx));
        }
        cx.notify();
    }

    fn new_file(&mut self, kind: NewFileKind, cx: &mut Context<Self>) {
        let Some(space) = self.selected(cx) else { return };
        let parent = self.target(&space.id);
        self.app_state.update(cx, |state, cx| state.space_new_file(&space.id, parent, kind, cx));
    }

    fn open_row(&mut self, space: &FolderSpace, row: &TreeRow, cx: &mut Context<Self>) {
        let entry = &row.entry;
        if entry.is_folder() {
            let key = format!("{}/{}", space.id, entry.path);
            if !self.expanded.remove(&key) {
                self.expanded.insert(key);
            }
            self.target_folder = Some((space.id.clone(), entry.path.clone()));
            cx.notify();
            return;
        }
        self.target_folder = Some((space.id.clone(), entry.parent().to_owned()));
        self.app_state.update(cx, |state, cx| state.open_file_window(&space.id, &entry.path, cx));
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

    fn render_sidebar(&mut self, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let selected_id = state.spaces.selected_space().map(|s| s.id.clone());
        let busy: HashSet<String> = state.spaces.presence.iter().filter(|(_, p)| !p.is_empty()).map(|(id, _)| id.clone()).collect();
        let query = self.search.as_ref().map(|s| s.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let spaces: Vec<FolderSpace> = state
            .spaces
            .list
            .iter()
            .filter(|s| query.is_empty() || s.name.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let loaded = state.spaces.loaded;
        let list_error = state.spaces.list_error.clone();

        let trailing = vec![
            header_icon_button("spaces-add", KitIcon::Plus, "Add a folder as a Space")
                .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx)))
                .into_any_element(),
            header_icon_button("spaces-search", KitIcon::Search, "Search Spaces")
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.search.take().is_none() {
                        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search Spaces"));
                        input.update(cx, |i, cx| i.focus(window, cx));
                        let sub = cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify());
                        this._subscriptions.push(sub);
                        this.search = Some(input);
                    }
                    cx.notify();
                }))
                .into_any_element(),
        ];

        let rows: Vec<AnyElement> = spaces
            .into_iter()
            .map(|space| {
                let selected = selected_id.as_deref() == Some(space.id.as_str());
                let active = busy.contains(&space.id);
                let id = space.id.clone();
                let remove_id = space.id.clone();
                let space_name = space.name.clone();
                let folder = space.path.clone();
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
                        this.new_folder = None;
                        this.app_state.update(cx, |state, cx| state.select_space(&id, cx));
                    }))
                    .child(Icon::new(KitIcon::Folder).size(px(16.0)).text_color(rush.icon))
                    .child(div().flex_1().min_w_0().truncate().text_size(TYPE_BODY).text_color(rush.text).child(space.name.clone()))
                    .when(active, |s| s.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent)))
                    .context_menu(move |menu, _, _| {
                        let folder = folder.clone();
                        let app_state = app_state.clone();
                        let remove_id = remove_id.clone();
                        let name = space_name.clone();
                        menu.item(PopupMenuItem::new("Show in Finder").on_click(move |_, _, _| {
                            let _ = open::that(&folder);
                        }))
                        .separator()
                        .item(PopupMenuItem::new("Remove from RushDino").on_click(move |_, window, cx| {
                            // Removing stops the bots at work in it, so it asks first.
                            let answer = window.prompt(
                                gpui::PromptLevel::Warning,
                                &format!("Remove {name} from RushDino?"),
                                Some("The folder and its files stay on disk. Bots working in it stop, and its file windows close."),
                                &["Remove", "Cancel"],
                                cx,
                            );
                            let (app_state, remove_id) = (app_state.clone(), remove_id.clone());
                            cx.spawn(async move |cx| {
                                if answer.await == Ok(0) {
                                    app_state.update(cx, |state, cx| state.remove_space(remove_id, cx));
                                }
                            })
                            .detach();
                        }))
                    })
                    .into_any_element()
            })
            .collect();

        v_flex()
            .w(px(PAGE_SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .child(sidebar_header_with("spaces-sidebar-header", trailing, window))
            .when_some(self.search.clone(), |this, search| {
                this.child(div().px_3().pb_2().child(field_control(Input::new(&search)).cleanable(true)))
            })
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
                            .child(div().h(px(28.0)).pt_2().px(px(10.0)).text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child("Spaces"))
                            .children(rows)
                            .when(loaded && self.app_state.read(cx).spaces.list.is_empty(), |this| {
                                this.child(div().px(px(10.0)).py_2().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child("No Spaces yet. Add a folder with +."))
                            })
                            .when_some(list_error, |this, err| {
                                this.child(div().px(px(10.0)).py_2().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err))
                            }),
                    ),
            )
            .child(
                div()
                    .px(px(18.0))
                    .pb_4()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child("A Space is any folder you add. Bots read and write only inside it."),
            )
            .into_any_element()
    }

    fn render_new_menu(&self, space: &FolderSpace, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let target = self.target(&space.id);
        let header = if target.is_empty() { format!("New in {}", space.name) } else { format!("New in {target}/") };
        let item = |label: &'static str, icon: KitIcon, shortcut: &'static str| {
            PopupMenuItem::element(move |_, cx| {
                let rush = *cx.rush_theme();
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(icon).size(px(15.0)).text_color(rush.icon))
                    .child(div().flex_1().child(label))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(shortcut))
            })
        };
        secondary_button("spaces-new")
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(Icon::new(KitIcon::Plus).size(px(14.0)))
                    .child("New")
                    .child(Icon::new(IconName::ChevronDown).size(px(12.0)).text_color(rush.icon)),
            )
            .dropdown_menu(move |menu, _, _| {
                let on = |f: fn(&mut SpacesView, &mut Window, &mut Context<SpacesView>)| {
                    let entity = entity.clone();
                    move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
                        let _ = entity.update(cx, |this, cx| f(this, window, cx));
                    }
                };
                menu.min_w(px(230.0))
                    .label(header.clone())
                    .item(item("Folder", KitIcon::Folder, "⇧⌘N").on_click(on(|this, window, cx| this.start_new_folder(window, cx))))
                    .separator()
                    .item(item("Canvas", KitIcon::PanelsTopLeft, "").on_click(on(|this, _, cx| this.new_file(NewFileKind::Canvas, cx))))
                    .item(item("Song", KitIcon::Music, "").on_click(on(|this, _, cx| this.new_file(NewFileKind::Song, cx))))
                    .item(item("Doc", KitIcon::FileText, "").on_click(on(|this, _, cx| this.new_file(NewFileKind::Doc, cx))))
                    .separator()
                    .item(item("Upload files…", KitIcon::Upload, "⌘O").on_click(on(|this, window, cx| this.upload(window, cx))))
            })
            .into_any_element()
    }

    fn render_filters(&self, entries: &[crate::models::spaces::TreeEntry], rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(rush.fill)
            .children(FileFilter::ALL.into_iter().map(|filter| {
                let selected = filter == self.filter;
                let count = filter_count(entries, filter);
                h_flex()
                    .id(SharedString::from(format!("spaces-filter-{}", filter.label())))
                    .h(px(24.0))
                    .px_2p5()
                    .gap_1()
                    .items_center()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_size(TYPE_SECONDARY)
                    .when(selected, |s| s.bg(rush.raised).text_color(rush.text).shadow(rush.shadow_control()))
                    .when(!selected, |s| s.text_color(rush.text_muted).hover(|s| s.text_color(rush.text)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter = filter;
                        cx.notify();
                    }))
                    .child(filter.label())
                    .child(div().text_color(if selected { rush.text_muted } else { rush.text_subtle }).child(count.to_string()))
            }))
            .into_any_element()
    }

    fn render_tree(&mut self, space: &FolderSpace, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Utc::now();
        let state = self.app_state.read(cx);
        let tree = state.spaces.trees.get(&space.id).cloned().unwrap_or_default();
        let presence: Vec<SpacePresence> = state.spaces.presence.get(&space.id).cloned().unwrap_or_default();
        let entries = match &tree {
            Load::Ready(tree) => tree.entries.clone(),
            Load::Failed(err) => {
                return div().py_3().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err.clone()).into_any_element();
            }
            _ => {
                return div().py_3().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child("Reading the folder…").into_any_element();
            }
        };
        let expanded: HashSet<String> = self
            .expanded
            .iter()
            .filter_map(|k| k.strip_prefix(&format!("{}/", space.id)).map(str::to_owned))
            .collect();
        let rows = visible_rows(&entries, &expanded, self.filter);
        let draft_at = self.new_folder.as_ref().filter(|d| d.space_id == space.id).map(|d| d.parent.clone());

        let mut out: Vec<AnyElement> = Vec::new();
        // A new folder at the root sits first.
        if draft_at.as_deref() == Some("") {
            out.push(self.render_draft_row(0, "", rush));
        }
        for (ix, row) in rows.iter().enumerate() {
            let working = presence.iter().find(|p| p.path.as_deref() == Some(row.entry.path.as_str()));
            out.push(self.render_tree_row(ix, space, row, working, now, rush, cx));
            if row.entry.is_folder() && row.expanded && draft_at.as_deref() == Some(row.entry.path.as_str()) {
                out.push(self.render_draft_row(row.depth + 1, &row.entry.path, rush));
            }
        }
        if out.is_empty() {
            let text = if self.filter == FileFilter::All { "This folder is empty. Add files or make one with New." } else { "No files of this kind." };
            out.push(div().px_4().py_3().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(text).into_any_element());
        }
        let truncated = matches!(&tree, Load::Ready(t) if t.truncated);
        v_flex()
            .gap_px()
            .rounded(RADIUS_LG)
            .overflow_hidden()
            .children(out)
            .when(truncated, |this| {
                this.child(div().px_4().py_2().bg(rush.item).text_size(TYPE_MICRO).text_color(rush.text_subtle).child("Some files are not listed: the folder is very large."))
            })
            .into_any_element()
    }

    fn render_draft_row(&self, depth: usize, parent: &str, rush: RushTheme) -> AnyElement {
        let Some(draft) = &self.new_folder else { return div().into_any_element() };
        h_flex()
            .h(px(ROW_HEIGHT - 3.0))
            .pl(px(16.0 + 20.0 * depth as f32 + 20.0))
            .pr_3()
            .gap_3()
            .items_center()
            .bg(rush.accent_surface)
            .child(file_icon_box(KitIcon::Folder, true, rush))
            .child(div().w(px(220.0)).child(field_control(Input::new(&draft.input))))
            .child(div().ml_auto().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(if parent.is_empty() { String::new() } else { format!("in {parent}/") }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tree_row(
        &self,
        ix: usize,
        space: &FolderSpace,
        row: &TreeRow,
        working: Option<&SpacePresence>,
        now: chrono::DateTime<chrono::Utc>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = row.entry.clone();
        let is_folder = entry.is_folder();
        // The folder New and Add files act in, as the New menu's "New in assets/" names it.
        let is_target = is_folder && self.target(&space.id) == entry.path;
        let title = if self.filter == FileFilter::All { entry.name().to_owned() } else { entry.path.clone() };
        let meta = entry_meta(&entry, now);
        let space_for_click = space.clone();
        let row_for_click = row.clone();
        let space_id = space.id.clone();
        let path = entry.path.clone();
        let abs = std::path::Path::new(&space.path).join(&entry.path);
        let app_state = self.app_state.clone();
        let drop_space = space.id.clone();
        let drop_target = if is_folder { entry.path.clone() } else { entry.parent().to_owned() };
        let drop_state = self.app_state.clone();
        h_flex()
            .id(SharedString::from(format!("space-tree-{ix}")))
            .h(px(ROW_HEIGHT))
            .pl(px(12.0 + 20.0 * row.depth as f32))
            .pr_3()
            .gap_2()
            .items_center()
            .bg(rush.item)
            .cursor_pointer()
            .hover(|s| s.bg(rush.item_raised))
            .when(is_target, |s| s.bg(rush.selection))
            .on_click(cx.listener(move |this, _, _, cx| this.open_row(&space_for_click, &row_for_click, cx)))
            .on_drop(move |paths: &ExternalPaths, _, cx| {
                let sources = paths.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect();
                drop_state.update(cx, |state, cx| state.space_import(&drop_space, drop_target.clone(), sources, cx));
            })
            .context_menu(move |menu, _, _| {
                let abs = abs.clone();
                let app_state = app_state.clone();
                let (space_id, path) = (space_id.clone(), path.clone());
                menu.item(PopupMenuItem::new("Show in Finder").on_click(move |_, _, _| {
                    let _ = open::that(abs.parent().unwrap_or(&abs));
                }))
                .separator()
                .item(PopupMenuItem::new("Move to trash").on_click(move |_, _, cx| {
                    app_state.update(cx, |state, cx| state.space_delete_entry(&space_id, path.clone(), cx));
                }))
            })
            .child(
                div().w(px(16.0)).flex_shrink_0().when(is_folder, |s| {
                    s.child(
                        Icon::new(if row.expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                            .size(px(14.0))
                            .text_color(rush.icon),
                    )
                }),
            )
            .child(file_icon_box(kind_icon(entry.kind), is_folder, rush))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(TYPE_BODY).text_color(rush.text).child(title))
                    .child(div().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(entry_detail(&entry))),
            )
            .map(|this| match working {
                Some(p) => this.child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_shrink_0()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.accent_text)
                        .child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent))
                        .child(format!(
                            "{} is {}",
                            if p.bot_name.is_empty() { p.bot_id.as_str() } else { p.bot_name.as_str() },
                            working_verb(entry.kind)
                        )),
                ),
                None => this.child(div().flex_shrink_0().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(meta)),
            })
            .into_any_element()
    }

    fn render_results(&self, space: &FolderSpace, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Utc::now();
        let results = self.app_state.read(cx).spaces.results.get(&space.id).cloned().unwrap_or_default();
        let items: Vec<SpaceResult> = match results {
            Load::Ready(items) => items,
            Load::Failed(err) => {
                return note(&err, rush.danger);
            }
            _ => return note("Reading results…", rush.text_subtle),
        };
        if items.is_empty() {
            return note("Nothing yet. Reports, docs and artifacts bots make for you land here.", rush.text_subtle);
        }
        let rows = items.into_iter().enumerate().map(|(ix, item)| {
            let detail = match (&item.conversation_title, item.summary.is_empty()) {
                (Some(title), _) if !title.is_empty() => format!("{} · from chat “{title}”", item.kind.label()),
                (_, false) => format!("{} · {}", item.kind.label(), item.summary),
                _ => item.kind.label().to_owned(),
            };
            let when = crate::models::spaces::ago(&item.created_at, now);
            let who = item.bot_name.clone().unwrap_or_default();
            let meta = match (who.is_empty(), when.is_empty()) {
                (false, false) => format!("{who} · {when}"),
                (false, true) => who,
                (true, _) => when,
            };
            let space_id = space.id.clone();
            let title = item.path.clone().unwrap_or_else(|| item.title.clone());
            h_flex()
                .id(SharedString::from(format!("space-result-{ix}")))
                .h(px(ROW_HEIGHT + 1.0))
                .px_3()
                .gap_3()
                .items_center()
                .bg(rush.item)
                .cursor_pointer()
                .hover(|s| s.bg(rush.item_raised))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &item.path {
                        this.app_state.update(cx, |state, cx| state.open_file_window(&space_id, path, cx));
                    } else if let Some(url) = item.url.as_deref().filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
                        let _ = open::that(url);
                    }
                }))
                .child(file_icon_box(kind_icon(item.kind), false, rush))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(TYPE_BODY).text_color(rush.text).child(title))
                        .child(div().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(detail)),
                )
                .child(div().flex_shrink_0().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(meta))
                .into_any_element()
        });
        v_flex().gap_px().rounded(RADIUS_LG).overflow_hidden().children(rows).into_any_element()
    }

    fn render_presence(&self, space: &FolderSpace, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let presence = state.spaces.presence.get(&space.id).cloned().unwrap_or_default();
        let agents = state.agents.clone();
        if presence.is_empty() {
            return note("No bot is working here now.", rush.text_subtle);
        }
        let rows = presence.into_iter().enumerate().map(|(ix, p)| {
            let agent = agents.iter().find(|a| a.id == p.bot_id);
            let name = agent.map(|a| a.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| if p.bot_name.is_empty() { p.bot_id.clone() } else { p.bot_name.clone() });
            let space_id = space.id.clone();
            let path = p.path.clone();
            h_flex()
                .id(SharedString::from(format!("space-presence-{ix}")))
                .h(px(ROW_HEIGHT + 1.0))
                .px_3()
                .gap_3()
                .items_center()
                .bg(rush.item)
                .when(path.is_some(), |s| s.cursor_pointer().hover(|s| s.bg(rush.item_raised)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &path {
                        this.app_state.update(cx, |state, cx| state.open_file_window(&space_id, path, cx));
                    }
                }))
                .child(render_bot_avatar(agent, &p.bot_id, 22.0, cx))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(TYPE_BODY).text_color(rush.text).child(name))
                        .child(div().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(presence_line(&p))),
                )
                .when(p.path.is_some(), |s| s.child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent)))
                .into_any_element()
        });
        v_flex().gap_px().rounded(RADIUS_LG).overflow_hidden().children(rows.collect::<Vec<_>>()).into_any_element()
    }

    fn render_main(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let Some(space) = self.selected(cx) else {
            let loaded = self.app_state.read(cx).spaces.loaded;
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().text_size(TYPE_BODY).text_color(rush.text_muted).child(if loaded {
                    "Add a folder as a Space. Bots read and write only inside it."
                } else {
                    "Reading your Spaces…"
                }))
                .when(loaded, |this| {
                    this.child(
                        primary_button("spaces-empty-add")
                            .label("Add a folder")
                            .on_click(cx.listener(|this, _, window, cx| this.add_space(window, cx))),
                    )
                })
                .into_any_element();
        };
        let entries = self
            .app_state
            .read(cx)
            .spaces
            .trees
            .get(&space.id)
            .and_then(|t| t.ready())
            .map(|t| t.entries.clone())
            .unwrap_or_default();
        let action_error = self.app_state.read(cx).spaces.action_error.clone();
        let target = self.target(&space.id);
        let breadcrumb_tail = if target.is_empty() { "Files".to_owned() } else { target.clone() };

        let header = window_drag(h_flex().id("spaces-header"))
            .px(px(PAGE_PAD_X))
            .pt(px(52.0))
            .pb_4()
            .gap_3()
            .items_end()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().truncate().text_size(TYPE_HEADING).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(space.name.clone()))
                    .child(div().truncate().font_family(MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_subtle).child(tilde(&space.path))),
            )
            .child(self.render_new_menu(&space, rush, cx))
            .child(
                primary_button("spaces-add-files")
                    .label("Add files")
                    .on_click(cx.listener(|this, _, window, cx| this.upload(window, cx))),
            );

        let files_col = v_flex()
            .flex_1()
            .min_w(px(280.0))
            .gap(px(SECTION_GAP))
            .child(
                h_flex()
                    .h(px(20.0))
                    .px_0p5()
                    .gap_1p5()
                    .items_center()
                    .text_size(TYPE_SECONDARY)
                    .child(
                        div()
                            .id("spaces-crumb-root")
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.target_folder = None;
                                cx.notify();
                            }))
                            .child(space.name.clone()),
                    )
                    .child(div().text_color(rush.text_subtle).child("/"))
                    .child(div().min_w_0().truncate().text_color(rush.text_subtle).child(breadcrumb_tail))
                    .child(
                        div()
                            .ml_auto()
                            .min_w_0()
                            .flex_shrink(1.0)
                            .truncate()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child("each file opens its own window"),
                    ),
            )
            .child(self.render_tree(&space, rush, cx));

        let side_col = v_flex()
            .flex_basis(px(412.0))
            .flex_shrink(1.0)
            .min_w(px(240.0))
            .max_w(px(412.0))
            .gap_4()
            .child(
                v_flex()
                    .gap(px(SECTION_GAP))
                    .child(column_label("Results", Some("what bots made from your chats"), rush))
                    .child(self.render_results(&space, rush, cx)),
            )
            .child(
                v_flex()
                    .gap(px(SECTION_GAP))
                    .child(column_label("Who is here", None, rush))
                    .child(self.render_presence(&space, rush, cx)),
            );

        let space_id = space.id.clone();
        let drop_state = self.app_state.clone();
        v_flex()
            .size_full()
            .child(header)
            .child(
                h_flex()
                    .px(px(PAGE_PAD_X))
                    .pb_4()
                    .gap_3()
                    .items_center()
                    .child(self.render_filters(&entries, rush, cx))
                    .when_some(action_error, |this, err| {
                        this.child(div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err))
                    }),
            )
            .child(
                div()
                    .id("spaces-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_drop(move |paths: &ExternalPaths, _, cx| {
                        let sources = paths.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect();
                        drop_state.update(cx, |state, cx| state.space_import(&space_id, String::new(), sources, cx));
                    })
                    .child(
                        h_flex()
                            .px(px(PAGE_PAD_X))
                            .pb_6()
                            .gap(px(20.0))
                            .items_start()
                            .child(files_col)
                            .child(side_col),
                    ),
            )
            .into_any_element()
    }
}

fn column_label(text: &'static str, hint: Option<&'static str>, rush: RushTheme) -> AnyElement {
    h_flex()
        .h(px(20.0))
        .px_0p5()
        .items_center()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_subtle)
        .child(text)
        .when_some(hint, |this, hint| {
            this.child(div().ml_auto().pl_2().min_w_0().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(hint))
        })
        .into_any_element()
}

fn note(text: &str, color: gpui::Hsla) -> AnyElement {
    div().px_0p5().py_2().text_size(TYPE_SECONDARY).text_color(color).child(text.to_owned()).into_any_element()
}

/// A file's kind icon on a small `canvas` square, as the mock's tree rows show it; folders
/// wear the accent text color.
fn file_icon_box(icon: KitIcon, folder: bool, rush: RushTheme) -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(28.0))
        .rounded(RADIUS_MD)
        .bg(rush.canvas)
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(px(15.0)).text_color(if folder { rush.accent_text } else { rush.icon }))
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
        let sidebar = self.render_sidebar(rush, window, cx);
        let main = self.render_main(rush, cx);
        div()
            .id("spaces")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(
                h_flex()
                    .size_full()
                    .child(sidebar)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(rush.canvas)
                            .rounded_tl(crate::theme::RADIUS_WORK)
                            .rounded_bl(crate::theme::RADIUS_WORK)
                            .child(main),
                    ),
            )
    }
}
