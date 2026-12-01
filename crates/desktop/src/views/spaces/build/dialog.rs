//! The New project dialog: a name and a local folder browsed on this machine, or a GitHub URL
//! cloned into a folder (docs/features/spaces.md, Build Space; desktop-app.md, the Build paragraph).

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _,
    ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::BuildSpaceView;
use super::load::create_repo_body;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::space_build::{FolderBrowseResult, FolderEntry, filter_folders};
use crate::theme::{
    RADIUS_LG, RADIUS_SM, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, field_control,
    ghost_button, icon_button, secondary_button, segmented_control,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Folder,
    Github,
}

pub(crate) struct ProjectDialog {
    pub kind: SourceKind,
    pub name: Entity<InputState>,
    pub url: Entity<InputState>,
    pub clone_into: Entity<InputState>,
    /// The folder to add: typed, or filled by Select / Use this folder.
    pub path: Entity<InputState>,
    /// Filters the shown folder's subfolders by name; cleared when another folder opens.
    pub filter: Entity<InputState>,
    pub browse: Option<FolderBrowseResult>,
    pub loading: bool,
    pub browse_error: Option<String>,
    pub error: Option<String>,
    pub saving: bool,
}

impl BuildSpaceView {
    pub(crate) fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Project name (optional)"));
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://github.com/owner/repo"));
        let clone_into = cx.new(|cx| InputState::new(window, cx).placeholder("~/RushDino/<repo>"));
        self.dialog_subs.clear();
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/your/project"));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter folders…"));
        for input in [&path, &filter] {
            self.dialog_subs.push(cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(d) = &mut this.dialog {
                        d.error = None;
                    }
                    cx.notify();
                }
            }));
        }
        path.update(cx, |p, cx| p.focus(window, cx));
        self.dialog = Some(ProjectDialog {
            kind: SourceKind::Folder,
            name,
            url,
            clone_into,
            path,
            filter,
            browse: None,
            loading: false,
            browse_error: None,
            error: None,
            saving: false,
        });
        self.browse(None, window, cx);
        cx.notify();
    }

    /// Opens a folder in the browser: clears the filter, and the list starts at its top.
    fn browse(&mut self, path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.dialog {
            d.loading = true;
            d.filter.update(cx, |f, cx| f.set_value("", window, cx));
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            if let Some(d) = &mut self.dialog {
                d.browse_error = Some("The server is not connected yet.".to_owned());
            }
            return;
        };
        let runtime = state.runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = tx.send(api.build_browse_folders(path.as_deref()).await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    if let Some(d) = &mut view.dialog {
                        match result {
                            Ok(browse) => {
                                d.loading = false;
                                d.browse = Some(browse);
                                d.browse_error = None;
                            }
                            Err(err) => {
                                d.loading = false;
                                d.browse_error = Some(err.message);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn save_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.dialog else {
            return;
        };
        let name = d.name.read(cx).value().to_string();
        let (source, clone_into) = match d.kind {
            SourceKind::Folder => (d.path.read(cx).value().trim().to_owned(), String::new()),
            SourceKind::Github => (d.url.read(cx).value().to_string(), d.clone_into.read(cx).value().to_string()),
        };
        if source.trim().is_empty() {
            d.error = Some(match d.kind {
                SourceKind::Folder => "Choose or enter a folder first.".to_owned(),
                SourceKind::Github => "Enter a GitHub repository URL.".to_owned(),
            });
            cx.notify();
            return;
        }
        if d.kind == SourceKind::Github && !crate::models::space_build::is_github_url(&source) {
            d.error = Some("Use a https://github.com/owner/repo or git@github.com:owner/repo.git URL.".to_owned());
            cx.notify();
            return;
        }
        d.saving = true;
        d.error = None;
        cx.notify();
        let body = create_repo_body(&source, &name, &clone_into);
        let view = cx.entity().downgrade();
        self.app_state.update(cx, move |s, cx| {
            s.build_create_repo(body, cx, move |_, error, cx| {
                let _ = view.update(cx, |view, cx| {
                    match error {
                        None => view.dialog = None,
                        Some(err) => {
                            if let Some(d) = &mut view.dialog {
                                d.saving = false;
                                d.error = Some(err);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        });
    }

    pub(crate) fn render_dialog(&mut self, rush: RushTheme, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.dialog else {
            return div().into_any_element();
        };
        let kind = d.kind;
        let this = cx.entity();
        let switch = segmented_control(
            "build-dialog-kind",
            &[(SourceKind::Folder, "Local folder"), (SourceKind::Github, "GitHub URL")],
            kind,
            &rush,
            move |value, _, cx| {
                this.update(cx, |view, cx| {
                    if let Some(d) = &mut view.dialog {
                        d.kind = value;
                        d.error = None;
                    }
                    cx.notify();
                });
            },
        );

        let source = match kind {
            SourceKind::Folder => self.folder_browser(rush, cx),
            SourceKind::Github => v_flex()
                .gap_2()
                .child(label("Repository", rush))
                .child(field_control(Input::new(&d.url)))
                .child(label("Clone into", rush))
                .child(field_control(Input::new(&d.clone_into)))
                .child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child("RushDino clones it with your own git credentials. Empty means ~/RushDino/<repo>."),
                )
                .into_any_element(),
        };
        let error = d.error.clone();
        let saving = d.saving;

        div()
            .id("build-dialog-scrim")
            .absolute()
            .inset_0()
            .bg(cx.theme().overlay)
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.dialog = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("build-dialog")
                    .w(px(520.0))
                    .max_h(gpui::relative(0.85))
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .h(px(52.0))
                            .px_4()
                            .child(div().flex_1().text_size(TYPE_HEADLINE).font_weight(FontWeight::MEDIUM).text_color(rush.text).child("New project"))
                            .child(
                                icon_button("build-dialog-close")
                                    .tooltip("Close")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dialog = None;
                                        cx.notify();
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(15.0))),
                            ),
                    )
                    .child(
                        div()
                            .id("build-dialog-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(
                                v_flex()
                                    .px_4()
                                    .pb_4()
                                    .gap_3()
                                    .child(label("Name", rush))
                                    .child(field_control(Input::new(&d.name)))
                                    .child(switch)
                                    .child(source),
                            ),
                    )
                    .child(
                        h_flex()
                            .px_4()
                            .py_3()
                            .gap_2()
                            .border_t_1()
                            .border_color(rush.hair)
                            .when_some(error, |this, err| {
                                this.child(div().flex_1().min_w_0().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err))
                            })
                            .child(
                                h_flex()
                                    .ml_auto()
                                    .gap_2()
                                    .child(ghost_button("build-dialog-cancel").label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                                        this.dialog = None;
                                        cx.notify();
                                    })))
                                    .child(
                                        secondary_button("build-dialog-save")
                                            .label(if kind == SourceKind::Github { "Clone and add" } else { "Add project" })
                                            .disabled(saving)
                                            .on_click(cx.listener(|this, _, _, cx| this.save_dialog(cx))),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn folder_browser(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.dialog else {
            return div().into_any_element();
        };
        let browse = d.browse.clone();
        let chosen = d.path.read(cx).value().trim().to_owned();
        let term = d.filter.read(cx).value().to_string();
        let error = d.browse_error.clone();
        let loading = d.loading && browse.is_none() && error.is_none();
        let parent = browse.as_ref().and_then(|b| b.parent_path.clone());
        let home = browse.as_ref().and_then(|b| b.home_path.clone());
        let current = browse.as_ref().map(|b| b.current_path.clone());
        let can_use_current = browse.as_ref().is_some_and(|b| b.can_select_current);
        let entries: Vec<FolderEntry> = browse
            .as_ref()
            .map(|b| filter_folders(&b.entries, &term).into_iter().cloned().collect())
            .unwrap_or_default();
        let none_here = browse.is_some() && entries.is_empty();

        let rows = entries.into_iter().map(|e| {
            let open = e.path.clone();
            let pick = e.path.clone();
            let selected = chosen == e.path;
            h_flex()
                .gap_1()
                .child(
                    h_flex()
                        .id(ElementId::Name(format!("build-folder-{}", e.path).into()))
                        .flex_1()
                        .min_w_0()
                        .h(px(30.0))
                        .px_2()
                        .gap_2()
                        .rounded(RADIUS_SM)
                        .text_size(TYPE_SECONDARY)
                        .cursor_pointer()
                        .hover(|s| s.bg(rush.fill))
                        .on_click(cx.listener(move |this, _, window, cx| this.browse(Some(open.clone()), window, cx)))
                        .child(Icon::new(KitIcon::Folder).size(px(15.0)).text_color(rush.icon))
                        .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(e.name.clone()))
                        .when(e.is_git_repo, |this| this.child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("git"))),
                )
                .child(
                    (if selected { secondary_button(SharedString::from(format!("build-folder-pick-{}", e.path))) } else { ghost_button(SharedString::from(format!("build-folder-pick-{}", e.path))) })
                        .xsmall()
                        .label(if selected { "Selected" } else { "Select" })
                        .disabled(!e.selectable)
                        .on_click(cx.listener(move |this, _, window, cx| this.choose_folder(pick.clone(), window, cx))),
                )
                .into_any_element()
        });

        let current_label = current.clone().unwrap_or_else(|| if loading { "Loading folders…".to_owned() } else { String::new() });
        v_flex()
            .gap_2()
            .child(label("Selected folder", rush))
            .child(field_control(Input::new(&d.path)))
            .child(
                v_flex()
                    .gap_2()
                    .p(px(10.0))
                    .rounded(RADIUS_LG)
                    .bg(rush.sunken)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                icon_button("build-folder-home")
                                    .tooltip("Home folder")
                                    .disabled(home.is_none())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(h) = home.clone() {
                                            this.browse(Some(h), window, cx);
                                        }
                                    }))
                                    .child(Icon::new(KitIcon::House).size(px(13.0))),
                            )
                            .child(
                                icon_button("build-folder-up")
                                    .tooltip("Parent folder")
                                    .disabled(parent.is_none())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(p) = parent.clone() {
                                            this.browse(Some(p), window, cx);
                                        }
                                    }))
                                    .child(Icon::new(KitIcon::ArrowUp).size(px(13.0))),
                            )
                            .child(div().flex_1().min_w_0().truncate().font_family(MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_muted).child(current_label))
                            .child(
                                secondary_button("build-folder-use-current")
                                    .label("Use this folder")
                                    .disabled(!can_use_current)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(c) = current.clone() {
                                            this.choose_folder(c, window, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(field_control(Input::new(&d.filter)))
                    .when_some(error, |this, err| this.child(div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err)))
                    .when(browse.as_ref().is_some_and(|b| !b.can_select_current), |this| {
                        this.child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Open a project subfolder inside your home directory to select it."),
                        )
                    })
                    .child(
                        // Keyed by the open folder, so a newly opened folder's list starts at its top.
                        div()
                            .id(ElementId::Name(format!("build-folder-list-{}", browse.as_ref().map(|b| b.current_path.as_str()).unwrap_or("")).into()))
                            .max_h(px(224.0))
                            .overflow_y_scrollbar()
                            .when(loading, |this| this.child(note("Loading folders…", rush)))
                            .when(none_here, |this| {
                                this.child(note(if term.trim().is_empty() { "No subfolders here." } else { "No matching folders." }, rush))
                            })
                            .children(rows),
                    ),
            )
            .into_any_element()
    }

    fn choose_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.dialog {
            d.error = None;
            d.path.update(cx, |p, cx| p.set_value(path, window, cx));
        }
        cx.notify();
    }
}

fn note(text: &'static str, rush: RushTheme) -> AnyElement {
    div().px_2().py_3().text_size(TYPE_MICRO).text_color(rush.text_muted).child(text).into_any_element()
}

fn label(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(text).into_any_element()
}
