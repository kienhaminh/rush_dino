//! Video workspace in a Space file window. The clip under the playhead is the
//! selection used by the inspector, the keyboard and the file's team chat.
mod inspector;
mod library;
mod timeline;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    relative,
};
use gpui_component::{
    Disableable as _, Selectable as _,
    button::Button,
    h_flex,
    input::Input,
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use rushdino_video::{Aspect, Edge, Edit, Project};

use super::super::piece_id;
use super::{
    FileWindow, file_name,
    jobs::{Output, footage, subtitle},
    time,
};
use crate::fonts::MONO_FONT_FAMILY;
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon, field_control_sm, ghost_button,
    primary_button, secondary_button, section_heading,
};
use crate::theme::{page_content_padding, segmented, toolbar_title};
use gpui_component::Icon;

impl FileWindow {
    pub(in crate::views::file_window) fn render_video(
        &self,
        rush: RushTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let v = &self.video;
        let Some(p) = v.project.as_ref() else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(rush.text_muted)
                .child(
                    v.save_error
                        .clone()
                        .unwrap_or_else(|| "Opening video…".into()),
                )
                .into_any_element();
        };
        let empty = p.clips.is_empty();
        let compact = width < 980.;
        let padding = page_content_padding(window);
        let short = window.viewport_size().height < px(650.);
        let view = cx.entity();
        let output = segmented(
            "video-mode",
            &[
                (0, "YouTube  16∶9"),
                (1, "TikTok / Reels  9∶16"),
                (2, "1∶1"),
            ],
            match p.aspect {
                Aspect::Landscape => 0,
                Aspect::Portrait => 1,
                Aspect::Square => 2,
            },
            &rush,
            move |mode, _, cx| {
                view.update(cx, |this, cx| {
                    let aspect = match mode {
                        0 => Aspect::Landscape,
                        1 => Aspect::Portrait,
                        _ => Aspect::Square,
                    };
                    this.edit_video(Edit::SetAspect { aspect }, cx);
                })
            },
        );
        let view = cx.entity();
        let framing = segmented(
            "video-frame",
            &[(false, "Fit"), (true, "Fill")],
            p.fill_frame,
            &rush,
            move |fill, _, cx| {
                view.update(cx, |this, cx| {
                    this.edit_video(Edit::SetFillFrame { fill }, cx)
                })
            },
        );
        let toolbar = h_flex()
            .h(px(46.))
            .px_3()
            .gap_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                action_icon("video-undo", KitIcon::Undo, "Undo edit")
                    .disabled(v.undo.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.video_history(false, cx))),
            )
            .child(
                action_icon("video-redo", KitIcon::Redo, "Redo edit")
                    .disabled(v.redo.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.video_history(true, cx))),
            )
            .child(div().mx_2().h(px(18.)).w(px(1.)).bg(rush.hair))
            .child(output)
            .child(div().ml_2().child(framing))
            .child(div().flex_1())
            .when(!compact, |row| {
                row.child(
                    div()
                        .mr_2()
                        .text_color(rush.text_muted)
                        .child(match p.aspect {
                            Aspect::Portrait => "1080 × 1920   ·   30 fps",
                            Aspect::Landscape => "1920 × 1080   ·   30 fps",
                            Aspect::Square => "1080 × 1080   ·   30 fps",
                        }),
                )
            })
            .child(
                ghost_button("video-srt")
                    .label("SRT")
                    .disabled(p.captions.is_empty())
                    .on_click(
                        cx.listener(|this, _, _, cx| this.export_video(Output::Subtitles, cx)),
                    ),
            )
            .child(
                primary_button("video-export")
                    .label("Export MP4")
                    .disabled(empty || v.exporting() || v.importing)
                    .on_click(cx.listener(|this, _, _, cx| this.export_video(Output::Movie, cx))),
            );
        v_flex()
            .size_full()
            .type_size(TYPE_MICRO)
            .child(toolbar)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .when(!v.theater, |row| {
                        row.child(self.video_library(p, rush, compact, cx))
                    })
                    .child(self.video_preview(p, rush, cx))
                    .when(!empty && !compact && !v.theater, |row| {
                        row.child(self.video_inspector(p, rush, false, cx))
                    }),
            )
            .child(self.video_timeline(p, rush, width, padding, short, cx))
            .child(self.video_status(rush, cx))
            .into_any_element()
    }

    fn video_status(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.video;
        let err = v
            .save_error
            .as_deref()
            .or(v.error.as_deref())
            .or(v.player.error());
        let status = if let Some(err) = err {
            err.to_owned()
        } else if v.importing {
            "Importing sources…".into()
        } else if let Some(job) = &v.job {
            if job.preview {
                "Preparing preview…"
            } else {
                "Exporting MP4…"
            }
            .into()
        } else if let Some(path) = &v.exported {
            format!(
                "Exported  {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        } else if v.saving {
            "Saving…".into()
        } else if v.dirty {
            "Unsaved changes".into()
        } else {
            "Saved in Space".into()
        };
        h_flex()
            .h(px(34.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rush.hair)
            .px_3()
            .gap_2()
            .text_color(if err.is_some() {
                rush.danger
            } else {
                rush.text_muted
            })
            .child(div().flex_1().min_w_0().truncate().child(status))
            .when(v.job.is_some(), |row| {
                row.child(
                    ghost_button("cancel-video")
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.video.job = None;
                            cx.notify();
                        })),
                )
            })
            .when(v.dirty && !v.saving, |row| {
                row.child(
                    ghost_button("video-draft")
                        .label("Save draft copy")
                        .on_click(
                            cx.listener(|this, _, _, cx| this.export_video(Output::Draft, cx)),
                        ),
                )
                .when(!v.conflict, |row| {
                    row.child(
                        secondary_button("retry-video")
                            .label("Retry save")
                            .on_click(cx.listener(|this, _, _, cx| this.save_video(cx))),
                    )
                })
                .when(v.conflict, |row| {
                    row.child(
                        secondary_button("reload-video")
                            .label("Discard & reload")
                            .on_click(cx.listener(|_, _, window, cx| {
                                let answer = window.prompt(
                                    gpui::PromptLevel::Warning,
                                    "Discard your local video edits?",
                                    Some("This loads the version saved in the Space."),
                                    &["Keep editing", "Discard"],
                                    cx,
                                );
                                cx.spawn(async move |this, cx| {
                                    if let Ok(1) = answer.await {
                                        let _ =
                                            this.update(cx, |this, cx| this.read_video(true, cx));
                                    }
                                })
                                .detach();
                            })),
                    )
                })
            })
            .when_some(v.exported.clone(), |row, path| {
                row.child(
                    secondary_button("open-video-export")
                        .label("Open file")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Err(e) = open::that(&path) {
                                this.video.error = Some(e.to_string());
                                cx.notify();
                            }
                        })),
                )
            })
            .when(
                err.is_none() && v.job.is_none() && v.exported.is_none(),
                |row| row.child("H.264  ·  AAC  ·  MP4"),
            )
            .into_any_element()
    }

    fn video_preview(&self, p: &Project, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.video;
        let empty = p.clips.is_empty();
        let preparing = v.job.as_ref().is_some_and(|j| j.preview);
        let image = v.player.image();
        let at = v.position;
        let disabled = empty || v.job.is_some();
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                v_flex()
                    .flex_1()
                    .size_full()
                    .min_h_0()
                    .bg(rush.sunken)
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .overflow_hidden()
                    .when(image.is_none(), |col| {
                        col.when(empty, |col| {
                            col.child(
                                Icon::new(KitIcon::Play)
                                    .size(crate::theme::ICON_TILE)
                                    .text_color(rush.icon),
                            )
                        })
                        .child(toolbar_title(div()).child(if empty {
                            "Start your video"
                        } else if preparing {
                            "Preparing preview…"
                        } else if v.proxy.is_some() {
                            "Loading frame…"
                        } else {
                            "Preview your edit"
                        }))
                        .when(empty, |col| {
                            let local = !self.app_state.read(cx).server_is_remote()
                                || self.path.starts_with("@local/");
                            col.child(div().text_color(rush.text_muted).child(if local {
                                "Import a video or choose one from Media."
                            } else {
                                "Choose a video from this Space."
                            }))
                            .when(local, |col| {
                                col.child(
                                    secondary_button("video-import-empty")
                                        .icon(KitIcon::Plus)
                                        .label("Import video")
                                        .disabled(v.importing)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.import_video(cx)),
                                        ),
                                )
                            })
                        })
                        .when(
                            !empty && !disabled && v.proxy.is_none(),
                            |col| {
                                col.child(
                                    secondary_button("video-build")
                                        .label("Build preview")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.render_movie(None, false, cx)
                                        })),
                                )
                            },
                        )
                    })
                    .children(image),
            )
            .child(
                h_flex()
                    .h(px(42.))
                    .px_3()
                    .flex_shrink_0()
                    .gap_1()
                    .border_t_1()
                    .border_color(rush.hair)
                    .child(
                        h_flex()
                            .flex_1()
                            .gap_1()
                            .font_family(MONO_FONT_FAMILY)
                            .child(div().text_color(rush.accent_text).child(time(at)))
                            .child(
                                div()
                                    .text_color(rush.text_muted)
                                    .child(format!("/ {}", time(p.frames()))),
                            ),
                    )
                    .child(
                        action_icon("video-back", KitIcon::ChevronLeft, "Previous frame  ←")
                            .disabled(empty || at == 0)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.seek_video(at.saturating_sub(1), cx)
                            })),
                    )
                    .child(
                        action_icon(
                            "video-play",
                            if v.player.is_playing() {
                                KitIcon::Pause
                            } else {
                                KitIcon::Play
                            },
                            if v.player.is_playing() {
                                "Pause  Space"
                            } else {
                                "Play  Space"
                            },
                        )
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.play_video(cx);
                        })),
                    )
                    .child(
                        action_icon("video-forward", KitIcon::ChevronRight, "Next frame  →")
                            .disabled(at + 1 >= p.frames())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.seek_video(at + 1, cx)),
                            ),
                    )
                    .child(
                        h_flex().flex_1().justify_end().child(
                            action_icon(
                                "video-theater",
                                KitIcon::Maximize,
                                if v.theater {
                                    "Show side panels"
                                } else {
                                    "Expand preview"
                                },
                            )
                            .disabled(empty)
                            .toggled(v.theater)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.video.theater = !this.video.theater;
                                cx.notify();
                            })),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn edit_button(
        &self,
        id: &'static str,
        label: &'static str,
        op: Edit,
        cx: &mut Context<Self>,
    ) -> Button {
        ghost_button(id)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.edit_video(op.clone(), cx);
            }))
    }
}
