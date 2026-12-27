//! Video workspace in a Space file page. The clip under the playhead is the
//! selection used by the inspector, the keyboard and the file's team chat.
mod inspector;
mod library;
mod retouch;
mod timeline;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Disableable as _, Selectable as _, h_flex, input::Input, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use rushdino_video::{Aspect, Edge, Edit, Project};

use super::super::{
    header::{KindActions, notice_line},
    piece_id,
};
use super::{
    FilePage, changes, file_name,
    jobs::{Output, footage, subtitle},
    time,
};
use crate::fonts::MONO_FONT_FAMILY;
use crate::theme::TypeScale as _;
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon,
    field_control, ghost_button, secondary_button, section_heading, segmented, toolbar_button,
    toolbar_primary,
};
use crate::theme::{menu_label, page_content_padding, stage_glow, stage_light, toolbar_title};
use gpui_component::Icon;

const LIBRARY_WIDTH: f32 = 256.;
const INSPECTOR_WIDTH: f32 = 245.;

/// A timecode update redraws its ancestors (picture and timeline) without
/// invalidating both side panels. Page changes, including cuts and caption
/// selection, still invalidate the controls and their event handlers.
pub(super) struct Panels {
    library: Entity<Side>,
    inspector: Entity<Side>,
    clock: Entity<Timecode>,
    tracks: Entity<timeline::Tracks>,
}

struct Timecode(WeakEntity<FilePage>);

impl Render for Timecode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self
            .0
            .upgrade()
            .map_or(0, |page| page.read(cx).video.position);
        div()
            .text_color(cx.rush_theme().accent_text)
            .child(time(at))
    }
}

struct Side {
    page: WeakEntity<FilePage>,
    inspector: bool,
}

impl Render for Side {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let content = self.page.update(cx, |page, cx| {
            let project = page.video.project.as_ref()?;
            Some(if self.inspector {
                page.video_inspector(project, rush, false, cx)
            } else {
                page.video_library(project, rush, false, cx)
            })
        });
        h_flex()
            .size_full()
            .items_stretch()
            .children(content.ok().flatten())
    }
}

impl Panels {
    pub(super) fn new(cx: &mut Context<FilePage>) -> Self {
        let page = cx.entity();
        let mut side = |inspector| {
            cx.new(|cx| {
                cx.observe(&page, |_, _, cx| cx.notify()).detach();
                Side {
                    page: page.downgrade(),
                    inspector,
                }
            })
        };
        Self {
            library: side(false),
            inspector: side(true),
            clock: cx.new(|_| Timecode(page.downgrade())),
            tracks: timeline::Tracks::new(&page, cx),
        }
    }

    pub(super) fn frame_changed(&self, cx: &mut gpui::App) {
        cx.notify(self.clock.entity_id());
    }
}

// NativeView cuts a hole through GPUI. Limit it to the picture itself so
// the ambient background remains visible around portrait and wide previews.
#[cfg(target_os = "macos")]
fn video_surface(view: gpui::NativeView, aspect: f32) -> AnyElement {
    gpui::canvas(
        move |area, window, cx| {
            let width = area.size.width.min(area.size.height * aspect);
            let height = width / aspect;
            let origin = area.origin
                + gpui::point(
                    (area.size.width - width) * 0.5,
                    (area.size.height - height) * 0.5,
                );
            let mut element = view.into_any_element();
            element.prepaint_as_root(origin, gpui::size(width, height).into(), window, cx);
            element
        },
        |_, mut element, window, cx| element.paint(window, cx),
    )
    .size_full()
    .into_any_element()
}

fn side_panel(side: &Entity<Side>, width: f32) -> AnyElement {
    side.clone()
        .cached(
            StyleRefinement::default()
                .w(px(width))
                .h_full()
                .flex_shrink_0(),
        )
        .into_any_element()
}

impl FilePage {
    pub(in crate::views::file_page) fn render_video(
        &self,
        rush: RushTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let v = &self.video;
        let Some(p) = v.project.as_ref() else {
            if let Some(error) = &v.buffer.save_error {
                return crate::theme::load_failed(
                    "video-retry",
                    "Couldn’t open video",
                    error,
                    cx.listener(|this, _, _, cx| this.load_video(cx)),
                    &rush,
                )
                .into_any_element();
            }
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(crate::theme::loading_line("Opening video…", &rush))
                .into_any_element();
        };
        if let Some(index) = v.selected() {
            v.retouch.sync(&p.clips[index], window, cx);
        }
        let empty = p.clips.is_empty();
        let compact = width < 980.;
        let padding = page_content_padding(window);
        // GPUI replays cached paint without rebuilding accessibility nodes.
        // Keep the controls in every tree sent to an assistive client.
        let cached = v
            .panels
            .as_ref()
            .filter(|_| !compact && !window.is_a11y_active());
        // A new project in a Space without footage is one question: which video to start from.
        let blank = empty && !v.library.as_ref().is_some_and(|files| !files.is_empty());
        v_flex()
            .size_full()
            .type_size(TYPE_MICRO)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .when(!v.theater && !blank, |row| {
                        row.child(match cached {
                            Some(panels) => side_panel(&panels.library, LIBRARY_WIDTH),
                            None => self.video_library(p, rush, compact, cx),
                        })
                    })
                    .child(self.video_preview(p, rush, cx))
                    .when(!empty && !compact && !v.theater, |row| {
                        row.child(match cached {
                            Some(panels) => side_panel(&panels.inspector, INSPECTOR_WIDTH),
                            None => self.video_inspector(p, rush, false, cx),
                        })
                    }),
            )
            .when(!empty, |page| {
                page.child(self.video_timeline(p, rush, width, padding, window, cx))
            })
            .into_any_element()
    }

    /// Undo, redo, subtitles and Export, in the page's header.
    pub(in crate::views::file_page) fn video_actions(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> KindActions {
        let v = &self.video;
        let Some(p) = v.project.as_ref() else {
            return KindActions::default();
        };
        let tools = vec![
            action_icon("video-undo", KitIcon::Undo2, "Undo  ⌘Z")
                .disabled(v.undo.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.video_history(false, cx)))
                .into_any_element(),
            action_icon("video-redo", KitIcon::Redo2, "Redo  ⇧⌘Z")
                .disabled(v.redo.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.video_history(true, cx)))
                .into_any_element(),
        ];
        let mut named = Vec::new();
        if v.proxy.is_none()
            && v.job.is_none()
            && (v.player.holds() || v.player.direct() || v.frame_request.is_some())
        {
            named.push(
                toolbar_button("video-build", &rush)
                    .label("Build Preview")
                    .on_click(cx.listener(|this, _, _, cx| this.render_movie(None, cx)))
                    .into_any_element(),
            );
        }
        if !p.captions.is_empty() {
            named.push(
                toolbar_button("video-srt", &rush)
                    .label("Export SRT")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.export_video(Output::Subtitles, cx)),
                    )
                    .into_any_element(),
            );
        }
        named.push(
            toolbar_primary("video-export")
                .label("Export MP4")
                .loading(v.exporting())
                .disabled(p.clips.is_empty() || v.exporting() || v.importing)
                .on_click(cx.listener(|this, _, _, cx| this.export_video(Output::Movie, cx)))
                .into_any_element(),
        );
        KindActions { tools, named }
    }

    /// What the video is busy with, or what went wrong: nothing while all is well.
    pub(in crate::views::file_page) fn video_notice(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let v = &self.video;
        v.project.as_ref()?;
        let error = v
            .buffer
            .save_error
            .as_deref()
            .or(v.error.as_deref())
            .or(v.player.error());
        let exporting = v.exporting();
        let said = if let Some(error) = error {
            error.to_owned()
        } else if v.importing {
            "Importing sources…".into()
        } else if exporting {
            "Exporting MP4…".into()
        } else if let Some(path) = &v.exported {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("Exported {name}")
        } else {
            return None;
        };
        let mut actions = Vec::new();
        if exporting {
            actions.push(
                crate::theme::cancel_button("cancel-video")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.video.job = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if v.dirty() && !v.buffer.saving && error.is_some() {
            actions.push(
                ghost_button("video-draft")
                    .label("Save Draft Copy")
                    .on_click(cx.listener(|this, _, _, cx| this.export_video(Output::Draft, cx)))
                    .into_any_element(),
            );
            actions.push(if v.has_conflict() {
                ghost_button("reload-video")
                    .label("Discard and Reload")
                    .on_click(cx.listener(|this, _, window, cx| this.ask_reload(window, cx)))
                    .into_any_element()
            } else {
                ghost_button("retry-video")
                    .label("Retry Save")
                    .on_click(cx.listener(|this, _, _, cx| this.save_video(cx)))
                    .into_any_element()
            });
        }
        if let Some(path) = v.exported.clone().filter(|_| error.is_none()) {
            actions.push(
                ghost_button("open-video-export")
                    .label("Open File")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = open::that(&path) {
                            this.video.error = Some(e.to_string());
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            );
        }
        Some(notice_line(said, error.is_some(), actions, &rush))
    }

    fn ask_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            "Discard your local video edits?",
            Some("This loads the version saved in the Space."),
            &["Keep Editing", "Discard"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if let Ok(1) = answer.await {
                let _ = this.update(cx, |this, cx| this.read_video(true, cx));
            }
        })
        .detach();
    }

    fn video_preview(&self, p: &Project, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.video;
        let empty = p.clips.is_empty();
        let preparing = v.job.as_ref().is_some_and(|j| j.preview);
        #[cfg(target_os = "macos")]
        let image = v
            .surface
            .clone()
            .filter(|_| !cx.is_test() && v.player.presenting())
            .map(|view| video_surface(view, v.player.shape()))
            .or_else(|| v.player.image());
        #[cfg(not(target_os = "macos"))]
        let image = v.player.image();
        let held = v.player.holds();
        let at = v.position;
        let playing = v.playing();
        let disabled = empty
            || v.exporting()
            || (preparing
                && !v.player.direct()
                && p.frames() <= super::AUTO_PREVIEW_FRAMES
                && !playing);
        let play = if playing {
            "Pause  Space"
        } else {
            "Play  Space"
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .size_full()
                    .min_h_0()
                    .bg(rush.sunken)
                    .justify_center()
                    .items_center()
                    .overflow_hidden()
                    .children(v.light().map(stage_light))
                    .children(self.mark(changes::PREVIEW, "Preview"))
                    .when(empty, |stage| stage.child(stage_glow(&rush)))
                    .child(match image {
                        Some(image) => div()
                            .relative()
                            .size_full()
                            .p_4()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(image)
                            .into_any_element(),
                        None if empty => self.video_start(p, rush, cx),
                        None if preparing || playing => {
                            crate::theme::loading_line("Preparing the preview…", &rush)
                                .into_any_element()
                        }
                        None if v.has_timeline()
                            || v.opening_sources.is_some()
                            || v.frame_request.is_some()
                            || v.dragging.is_some() =>
                        {
                            crate::theme::loading_line("Loading the frame…", &rush)
                                .into_any_element()
                        }
                        None => secondary_button("video-build")
                            .icon(KitIcon::Play)
                            .label("Build Preview")
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| this.render_movie(None, cx)))
                            .into_any_element(),
                    })
                    // The picture on screen stays while a new preview is made behind it.
                    .when(
                        held && (preparing || v.frame_request.is_some() || playing),
                        |stage| {
                            stage.child(
                                crate::theme::capsule_surface(div(), &rush)
                                    .absolute()
                                    .bottom_4()
                                    .px_3()
                                    .py_1p5()
                                    .child(crate::theme::loading_line(
                                        "Updating the preview…",
                                        &rush,
                                    )),
                            )
                        },
                    ),
            )
            .when(!empty, |page| {
                page.child(
                    h_flex()
                        .h(px(48.))
                        .px_3()
                        .flex_shrink_0()
                        .gap_1()
                        .items_center()
                        .child(
                            h_flex()
                                .flex_1()
                                .gap_1()
                                .font_family(MONO_FONT_FAMILY)
                                .child(match &v.panels {
                                    Some(panels) => panels.clock.clone().into_any_element(),
                                    None => div()
                                        .text_color(rush.accent_text)
                                        .child(time(at))
                                        .into_any_element(),
                                })
                                .child(
                                    div()
                                        .text_color(rush.text_muted)
                                        .child(format!("/ {}", time(p.frames()))),
                                ),
                        )
                        .child(crate::theme::toolbar_group(
                            [
                                action_icon(
                                    "video-back",
                                    KitIcon::ChevronLeft,
                                    "Previous frame  ←",
                                )
                                .disabled(empty || at == 0)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.seek_video(at.saturating_sub(1), cx),
                                )),
                                ghost_button("video-play")
                                    .icon(if playing {
                                        KitIcon::Pause
                                    } else {
                                        KitIcon::Play
                                    })
                                    .w(px(40.))
                                    .p_0()
                                    .tooltip(play)
                                    .accessibility_label(play)
                                    .disabled(disabled)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        window.focus(&this.focus, cx);
                                        this.play_video(cx);
                                    })),
                                action_icon(
                                    "video-forward",
                                    KitIcon::ChevronRight,
                                    "Next frame  →",
                                )
                                .disabled(at + 1 >= p.frames())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.seek_video(at + 1, cx)),
                                ),
                            ],
                            &rush,
                        ))
                        .child(
                            h_flex()
                                .flex_1()
                                .justify_end()
                                .items_center()
                                .gap_2()
                                .child(self.frame_menu(p, rush, cx))
                                .child(crate::theme::toolbar_group(
                                    [action_icon(
                                        "video-theater",
                                        KitIcon::Maximize,
                                        if v.theater {
                                            "Show side panels"
                                        } else {
                                            "Expand preview"
                                        },
                                    )
                                    .disabled(empty)
                                    .selected(v.theater)
                                    .toggled(v.theater)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.video.theater = !this.video.theater;
                                            cx.notify();
                                        },
                                    ))],
                                    &rush,
                                )),
                        ),
                )
            })
            .into_any_element()
    }

    /// The page of a project without a clip: import one, in the shape it is for.
    fn video_start(&self, p: &Project, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let has_files = self
            .video
            .library
            .as_ref()
            .is_some_and(|files| !files.is_empty());
        v_flex()
            .items_center()
            .gap_2()
            .p_6()
            .text_center()
            .child(
                Icon::new(KitIcon::Film)
                    .size(crate::theme::ICON_TILE)
                    .text_color(rush.icon),
            )
            .child(toolbar_title(div()).child("Start your video"))
            .child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(if has_files {
                        "Import a video or choose one from Media."
                    } else {
                        "Import a video, then cut, caption and export it here."
                    }),
            )
            .child(
                h_flex()
                    .mt_2()
                    .gap_2()
                    .child(
                        secondary_button("video-import-empty")
                            .icon(KitIcon::Plus)
                            .label("Import Video")
                            .loading(self.video.importing)
                            .disabled(self.video.importing)
                            .on_click(cx.listener(|this, _, _, cx| this.import_video(cx))),
                    )
                    .child(self.frame_menu(p, rush, cx)),
            )
            .into_any_element()
    }

    /// The shape of the finished video, and how a picture of another shape sits in it.
    fn frame_menu(&self, p: &Project, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let (shape, fill) = (p.aspect.clone(), p.fill_frame);
        let page = cx.entity().downgrade();
        toolbar_button("video-frame", &rush)
            .child(menu_label(aspect_ratio(&shape), &rush))
            .accessibility_label(format!("Shape of the video, {}", aspect_ratio(&shape)))
            .dropdown_menu(move |menu: Menu, _, _| {
                let edit = |op: Edit| {
                    let page = page.clone();
                    move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                        let _ = page.update(cx, |this, cx| this.edit_video(op.clone(), cx));
                    }
                };
                let menu = [
                    (Aspect::Landscape, "YouTube  1920 × 1080"),
                    (Aspect::Portrait, "TikTok, Reels  1080 × 1920"),
                    (Aspect::Square, "Square  1080 × 1080"),
                ]
                .into_iter()
                .fold(menu, |menu, (aspect, label)| {
                    menu.item(
                        MenuItem::new(label)
                            .checked(aspect == shape)
                            .on_click(edit(Edit::SetAspect { aspect })),
                    )
                });
                [(false, "Fit Whole Picture"), (true, "Fill the Frame")]
                    .into_iter()
                    .fold(menu.separator(), |menu, (to, label)| {
                        menu.item(
                            MenuItem::new(label)
                                .checked(to == fill)
                                .on_click(edit(Edit::SetFillFrame { fill: to })),
                        )
                    })
            })
            .into_any_element()
    }

    fn edit_button(
        &self,
        id: &'static str,
        label: &'static str,
        op: Edit,
        cx: &mut Context<Self>,
    ) -> crate::theme::ThemeButton {
        ghost_button(id)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.edit_video(op.clone(), cx);
            }))
    }
}

fn aspect_ratio(aspect: &Aspect) -> &'static str {
    match aspect {
        Aspect::Landscape => "16∶9",
        Aspect::Portrait => "9∶16",
        Aspect::Square => "1∶1",
    }
}
