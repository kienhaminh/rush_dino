//! The page's one header row: Back and the trail to the file, whether its edits are saved, who
//! is in it, and what can be done with it. A kind's own actions (Export, Properties) sit in the
//! same row, so no page stacks a second bar under it.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, Selectable as _, h_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::canvas::Panel;
use super::{FileKind, FilePage, Leave};
use crate::models::spaces::{ago, file_name, parent_path};
use crate::shell::{WINDOW_HEADER_HEIGHT, header_icon_button, row_start, window_drag};
use crate::theme::TypeScale as _;
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{RushTheme, TYPE_MICRO, action_icon, toolbar_group};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::composer::kind_icon;
use crate::views::spaces::{TRAIL_PAD_X, open_step, trail};

/// Bots shown at work in the file before the rest go uncounted.
const FACES: usize = 4;
/// Below this page width the trail keeps only the closest folder.
const TRAIL_COMPACT: f32 = 760.0;

/// The panel at the page's side: the team chat, or a canvas's properties.
pub(super) struct SidePanel {
    pub open: bool,
    /// Beside the editor, or floating over it when the page has no room for both.
    pub docked: bool,
    pub width: f32,
}

/// What can be done with a file of one kind, as the header groups it: small tools as icons on one
/// capsule, and what carries a name on a capsule each, the most important last.
#[derive(Default)]
pub(super) struct KindActions {
    pub tools: Vec<AnyElement>,
    pub named: Vec<AnyElement>,
}

/// What a kind's editor keeps when the team chat docks beside it; with less, the chat floats
/// over it.
fn room(kind: FileKind) -> f32 {
    match kind {
        FileKind::Doc | FileKind::Text | FileKind::Table => 560.0,
        FileKind::Song | FileKind::Video => 700.0,
        _ => 520.0,
    }
}

impl FilePage {
    pub(super) fn panel(&mut self, cx: &App) -> SidePanel {
        if self.kind.holds_frames() {
            self.canvas_editor.narrow = self.width < super::canvas::INSPECTOR_FROM;
            return SidePanel {
                open: self.canvas_panel_open(),
                docked: true,
                width: self.canvas_editor.panel.width(),
            };
        }
        let width = if self.artifact.is_some() {
            (self.width * 0.39).clamp(304., 372.)
        } else {
            super::team::TEAM_WIDTH
        };
        SidePanel {
            open: self
                .artifact
                .as_ref()
                .map_or_else(|| self.app_state.read(cx).file_panel, |panel| panel.open),
            docked: self.artifact.is_some() || self.width - width >= room(self.kind),
            width,
        }
    }

    pub(super) fn render_header(
        &self,
        rush: RushTheme,
        panel: &SidePanel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folder = parent_path(&self.path).to_owned();
        let title = h_flex()
            .min_w_0()
            .px(px(TRAIL_PAD_X))
            .gap_1p5()
            .items_center()
            .child(
                Icon::new(kind_icon(self.kind))
                    .size(crate::theme::ICON_MD)
                    .flex_shrink_0()
                    .text_color(rush.icon),
            )
            .child(open_step(file_name(&self.path).to_owned(), &rush))
            .into_any_element();
        let page = cx.entity().downgrade();
        let place = if self.artifact.is_some() {
            gpui_component::v_flex()
                .min_w_0()
                .child(
                    crate::theme::section_heading(div())
                        .truncate()
                        .text_color(rush.text)
                        .child(file_name(&self.path).to_owned()),
                )
                .children(self.edits_line(cx).map(|line| {
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(line)
                }))
                .into_any_element()
        } else if self.app_state.read(cx).plugins.view_enabled("space") {
            trail(
                &folder,
                title,
                self.width < TRAIL_COMPACT,
                &rush,
                move |path, window, cx| {
                    let to = Leave::Folder(path.to_owned());
                    let _ = page.update(cx, |this, cx| this.leave(to, window, cx));
                },
            )
            .into_any_element()
        } else {
            title
        };
        let KindActions { tools, named } = self.kind_actions(rush, cx);
        window_drag(h_flex().id("file-header"))
            .relative()
            .w_full()
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .pl(if self.artifact.is_some() {
                crate::shell::lights_padding(
                    px(12.),
                    px(0.),
                    crate::shell::traffic_lights_hidden(window),
                )
            } else {
                row_start(px(12.0), self.app_state.read(cx), window)
            })
            .pr(crate::shell::HEADER_EDGE_INSET)
            .when(self.artifact.is_none(), |row| {
                row.child(toolbar_group(
                    [
                        header_icon_button("file-back", KitIcon::ChevronLeft, "Back").on_click(
                            cx.listener(|this, _, window, cx| this.leave(Leave::Back, window, cx)),
                        ),
                    ],
                    &rush,
                ))
            })
            .child(place)
            .children(
                self.edits_line(cx)
                    .filter(|_| self.artifact.is_none())
                    .map(|line| {
                        div()
                            .flex_shrink_0()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(line)
                    }),
            )
            .when(self.width >= TRAIL_COMPACT, |row| {
                row.children(self.viewer.facts().into_iter().map(|fact| {
                    div()
                        .flex_shrink_0()
                        .pr_2()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(fact)
                }))
            })
            .child(div().flex_1())
            .children(self.faces(cx))
            .when(!tools.is_empty(), |row| {
                row.child(toolbar_group(tools, &rush))
            })
            .children(named)
            .child(toolbar_group(self.page_group(panel, cx), &rush))
            .into_any_element()
    }

    /// What became of the edits: "Edited", "Saving…" or, on a document, when it was saved.
    fn edits_line(&self, cx: &App) -> Option<String> {
        if self.saving() {
            return Some("Saving…".to_owned());
        }
        if self.unsaved(cx) {
            return Some("Edited".to_owned());
        }
        if self.export.is_running() {
            return Some("Exporting…".to_owned());
        }
        let saved = self.document.saved_at()?;
        let when = ago(saved, chrono::Utc::now());
        if self.artifact.is_some() {
            return match when.as_str() {
                "" => None,
                "now" => Some("Updated just now".into()),
                "yesterday" => Some("Updated yesterday".into()),
                _ => Some(format!("Updated {when} ago")),
            };
        }
        (self.width >= TRAIL_COMPACT).then(|| format!("Saved {when}"))
    }

    fn saving(&self) -> bool {
        self.document.is_saving()
            || self.song.is_saving()
            || self.video.is_saving()
            || self.canvas_editor.is_saving()
    }

    /// The bots at work in the file now.
    fn faces(&self, cx: &App) -> Option<AnyElement> {
        let state = self.app_state.read(cx);
        state.plugins.view_enabled("space").then_some(())?;
        let here = state.spaces.presence.get(&self.space_id)?;
        let mut faces = here
            .iter()
            .filter(|p| p.path.as_deref() == Some(self.path.as_str()))
            .take(FACES)
            .map(|p| {
                div().ml(px(-6.0)).child(render_bot_avatar(
                    state.agents.iter().find(|a| a.id == p.bot_id),
                    &p.bot_id,
                    24.0,
                    cx,
                ))
            })
            .peekable();
        faces.peek()?;
        Some(
            h_flex()
                .flex_shrink_0()
                .pl(px(6.0))
                .pr_1()
                .children(faces)
                .into_any_element(),
        )
    }

    fn kind_actions(&self, rush: RushTheme, cx: &mut Context<Self>) -> KindActions {
        match self.kind {
            FileKind::Video => self.video_actions(rush, cx),
            FileKind::Song => self.song_actions(rush, cx),
            FileKind::Canvas | FileKind::Slides => self.canvas_actions(cx),
            FileKind::Doc | FileKind::Text | FileKind::Table => self.document_actions(rush, cx),
            FileKind::Office => self.office_actions(cx),
            _ => KindActions::default(),
        }
    }

    /// What every kind has: Export, the side panel's switches, and More.
    fn page_group(&self, panel: &SidePanel, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut actions: Vec<_> = self.export_menu(cx).into_iter().collect();
        if self.kind.holds_frames() {
            actions.extend(
                [
                    (
                        Panel::Properties,
                        KitIcon::SlidersHorizontal,
                        "properties",
                        "canvas-properties",
                    ),
                    (
                        Panel::Team,
                        KitIcon::MessagesSquare,
                        if self.artifact.as_ref().is_some_and(|a| a.thread.is_some()) {
                            "thread"
                        } else {
                            "team chat"
                        },
                        "canvas-team",
                    ),
                ]
                .map(|(which, icon, name, id)| {
                    let shown = panel.open && self.canvas_editor.panel == which;
                    let label = format!("{} {name}", if shown { "Hide" } else { "Show" });
                    action_icon(id, icon, label)
                        .selected(shown)
                        .toggled(shown)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.canvas_editor.open = Some(!shown);
                            this.canvas_editor.panel = which;
                            if !shown && !which.fits_with_layers(this.width) {
                                this.board.layers_open = Some(false);
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                }),
            );
            actions.push(self.more_menu(cx));
            return actions;
        }
        let open = panel.open;
        actions.push(
            action_icon(
                "file-team",
                KitIcon::MessagesSquare,
                if open { "Hide chat" } else { "Show chat" },
            )
            .selected(open)
            .toggled(open)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(panel) = &mut this.artifact {
                    panel.open = !open;
                    cx.notify();
                    return;
                }
                this.app_state.update(cx, |state, cx| {
                    state.file_panel = !open;
                    cx.notify();
                });
            }))
            .into_any_element(),
        );
        actions.push(self.more_menu(cx));
        actions
    }

    /// What there is to say about the file itself, in one line under the header: it could not
    /// be saved, it changed elsewhere, only a part of it is shown.
    pub(super) fn render_notice(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(reason) = &self.detached_reason {
            let mut actions = Vec::new();
            let can_export = match self.kind {
                FileKind::Doc | FileKind::Text | FileKind::Table => self.document.is_loaded(),
                FileKind::Song => self.song.has_song(),
                FileKind::Video => self.video.has_project(),
                FileKind::Canvas | FileKind::Slides => self.has_exportable_canvas_frame(),
                _ => false,
            };
            if can_export {
                actions.push(
                    crate::theme::ghost_button("file-detached-export")
                        .label("Save Draft Copy")
                        .on_click(cx.listener(|this, _, _, cx| match this.kind {
                            FileKind::Doc | FileKind::Text | FileKind::Table => {
                                this.export_document_copy(cx)
                            }
                            FileKind::Song => this.export_song(true, cx),
                            FileKind::Video => this.export_video_draft(cx),
                            FileKind::Canvas | FileKind::Slides => {
                                this.export_first_canvas_draft(cx)
                            }
                            _ => {}
                        }))
                        .into_any_element(),
                );
            }
            return Some(notice_line(reason.clone(), true, actions, &rush));
        }
        if let Some(notice) = self.export_notice(&rush, cx) {
            return Some(notice);
        }
        match self.kind {
            FileKind::Canvas | FileKind::Slides => self.canvas_notice(rush, cx),
            FileKind::Song => self.song_notice(rush, cx),
            FileKind::Video => self.video_notice(rush, cx),
            FileKind::Doc | FileKind::Text | FileKind::Table => self.document_notice(rush, cx),
            FileKind::Office => self.office_notice(rush, cx),
            _ => None,
        }
    }

    fn more_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let page = cx.entity().downgrade();
        let shortcuts = self.kind == FileKind::Doc && self.document.is_loaded();
        let source = self
            .document
            .table
            .as_ref()
            .filter(|_| self.document.is_loaded())
            .map(|table| table.source);
        action_icon("file-more", KitIcon::Ellipsis, "More")
            .dropdown_menu(move |menu: Menu, _, _| {
                let on = |act: fn(&mut FilePage, &mut Context<FilePage>)| {
                    let page = page.clone();
                    move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = page.update(cx, act);
                    }
                };
                menu.item(MenuItem::new("Show in Finder").on_click(on(|this, cx| {
                    let (id, path) = (this.space_id.clone(), this.path.clone());
                    this.app_state
                        .update(cx, |state, cx| state.reveal_file(&id, &path, cx));
                })))
                .item(
                    MenuItem::new("Open in Default App")
                        .on_click(on(|this, cx| this.open_elsewhere(cx))),
                )
                .item(MenuItem::new("Copy Path").on_click(on(|this, cx| {
                    if let Some(file) = this.local_file(cx) {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                            file.to_string_lossy().into_owned(),
                        ));
                    }
                })))
                .when_some(source, |menu, source| {
                    let page = page.clone();
                    let label = if source { "Show Table" } else { "Show Source" };
                    menu.separator()
                        .item(MenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = page.update(cx, |this, cx| {
                                this.switch_table_source(window, cx);
                            });
                        }))
                })
                .when(shortcuts, |menu| {
                    menu.separator().item(
                        MenuItem::new("Keyboard Shortcuts")
                            .keys("⌘/")
                            .on_click(on(|this, cx| this.toggle_shortcuts(cx))),
                    )
                })
            })
            .into_any_element()
    }

    /// The file on this computer.
    pub(super) fn local_file(&self, cx: &App) -> Option<std::path::PathBuf> {
        self.api(cx)?
            .local_space_path(&self.space_id, &self.path)
            .ok()
    }

    /// Hands the file to the app the system opens it with.
    pub(super) fn open_elsewhere(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.local_file(cx) else {
            return;
        };
        if let Err(err) = open::that(file) {
            self.error = Some(format!("Could not open the file: {err}"));
            cx.notify();
        }
    }
}

/// The line [`FilePage::render_notice`] shows: tinted when something went wrong, with what can
/// be done about it at its end.
pub(super) fn notice_line(
    text: impl Into<gpui::SharedString>,
    wrong: bool,
    actions: Vec<AnyElement>,
    rush: &RushTheme,
) -> AnyElement {
    let (face, ink) = if wrong {
        (rush.danger_surface, rush.danger)
    } else {
        (rush.item, rush.text_muted)
    };
    h_flex()
        .flex_shrink_0()
        .w_full()
        .min_h(px(36.0))
        .px_4()
        .py_1()
        .gap_2()
        .items_center()
        .bg(face)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .type_size(TYPE_MICRO)
                .text_color(ink)
                .child(text.into()),
        )
        .children(actions)
        .into_any_element()
}
