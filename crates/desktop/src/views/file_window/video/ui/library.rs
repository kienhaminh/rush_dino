use super::*;
use crate::theme::{SmoothHoverExt as _, TypeScale as _};

impl FileWindow {
    pub(super) fn video_library(
        &self,
        p: &Project,
        rush: RushTheme,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let v = &self.video;
        let entries = v.library.as_deref().unwrap_or_default();
        let clip_tab = compact && !p.clips.is_empty() && v.clip_tab;
        let tabs = TabBar::new("video-tabs")
            .underline()
            .child(Tab::new().label("Media"))
            .child(Tab::new().label("Text"))
            .when(compact && !p.clips.is_empty(), |tabs| {
                tabs.child(Tab::new().label("Clip"))
            })
            .selected_index(if clip_tab {
                2
            } else {
                usize::from(v.show_text)
            })
            .on_click(cx.listener(|this, &index, _, cx| {
                this.video.show_text = index == 1;
                this.video.clip_tab = index == 2;
                cx.notify();
            }));
        v_flex()
            .w(px(if compact { 238. } else { 256. }))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            .child(
                div()
                    .px_3()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(tabs),
            )
            .when(clip_tab, |col| {
                col.child(self.video_inspector(p, rush, true, cx))
            })
            .when(v.show_text && !clip_tab, |col| {
                col.child(self.video_text(p, rush, cx))
            })
            .when(!v.show_text && !clip_tab, |col| {
                col.child(
                    h_flex()
                        .flex_shrink_0()
                        .p_3()
                        .gap_1()
                        .child(
                            secondary_button("video-import")
                                .icon(KitIcon::Plus)
                                .label("Import files")
                                .disabled(v.importing)
                                .on_click(cx.listener(|this, _, _, cx| this.import_video(cx))),
                        )
                        .child(div().flex_1())
                        .child(
                            action_icon("video-refresh", KitIcon::RefreshCw, "Refresh Space files")
                                .disabled(v.refreshing)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.refresh_video_library(cx)),
                                ),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .px_2()
                        .gap_1()
                        .when(entries.is_empty(), |col| {
                            col.child(div().p_2().text_color(rush.text_muted).child(
                                if v.refreshing {
                                    "Loading files…"
                                } else {
                                    "Import video, images or SRT / VTT subtitles."
                                },
                            ))
                        })
                        .children(entries.iter().enumerate().map(|(i, e)| {
                            let path = e.path.clone();
                            let movie = footage(&path);
                            let sub = subtitle(&path);
                            let enabled = !v.importing && (movie || !p.clips.is_empty());
                            let overlay_path = path.clone();
                            let label = if movie {
                                "Add clip"
                            } else if sub {
                                "Import captions"
                            } else {
                                "Add overlay"
                            };
                            h_flex()
                                .id(piece_id("video-source", i))
                                .h(px(54.))
                                .flex_shrink_0()
                                .gap_1()
                                .px_2()
                                .rounded(RADIUS_SM)
                                .smooth()
                                .when(enabled, |row| {
                                    row.cursor_pointer()
                                        .hover_bg(rush.fill)
                                        .active_bg(rush.selection)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            window.focus(&this.focus, cx);
                                            if movie || sub {
                                                this.add_video_sources(
                                                    vec![path.clone()],
                                                    false,
                                                    cx,
                                                );
                                            } else {
                                                this.video_overlay(path.clone(), cx);
                                            }
                                        }))
                                })
                                .child(
                                    div()
                                        .w(px(52.))
                                        .h(px(34.))
                                        .rounded(RADIUS_SM)
                                        .overflow_hidden()
                                        .bg(rush.fill)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .flex_shrink_0()
                                        .child(
                                            if let Some(pic) = v
                                                .media
                                                .strip(&e.path)
                                                .and_then(|s| s.pictures.first())
                                            {
                                                gpui::img(gpui::ImageSource::Render(pic.clone()))
                                                    .size_full()
                                                    .into_any_element()
                                            } else {
                                                Icon::new(if movie {
                                                    KitIcon::Play
                                                } else if sub {
                                                    KitIcon::FileText
                                                } else {
                                                    KitIcon::File
                                                })
                                                .size(crate::theme::ICON_MD)
                                                .text_color(rush.icon)
                                                .into_any_element()
                                            },
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .truncate()
                                                .type_size(TYPE_SECONDARY)
                                                .child(e.name().to_owned()),
                                        )
                                        .child(div().truncate().text_color(rush.text_muted).child(
                                            if e.parent().is_empty() {
                                                label.to_owned()
                                            } else {
                                                format!("{label} · {}", e.parent())
                                            },
                                        )),
                                )
                                .when(movie && !p.clips.is_empty(), |row| {
                                    row.child(
                                        ghost_button(piece_id("video-overlay", i))
                                            .label("Layer")
                                            .tooltip("Overlay at the playhead for up to 3 seconds")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.video_overlay(overlay_path.clone(), cx);
                                            })),
                                    )
                                })
                        }))
                        .overflow_y_scrollbar(),
                )
            })
            .into_any_element()
    }

    fn video_overlay(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(p) = &self.video.project else { return };
        let start = self.video.position;
        self.edit_video(
            Edit::AddOverlay {
                path,
                start,
                end: (start + 90).min(p.frames()),
            },
            cx,
        );
    }

    fn video_text(&self, p: &Project, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let v = &self.video;
        let Some(input) = &v.input else {
            return div().into_any_element();
        };
        let editing = v.editing_cue.is_some();
        let empty = p.clips.is_empty();
        v_flex()
            .flex_1()
            .min_h_0()
            .p_2()
            .gap_2()
            .child(field_control_sm(Input::new(input)))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        secondary_button("video-caption")
                            .label(if editing { "Update" } else { "Caption" })
                            .disabled(empty)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.commit_video_text(false, window, cx)
                            })),
                    )
                    .when(editing, |row| {
                        row.child(ghost_button("video-reset-text").label("Cancel").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.set_video_text(None, window, cx)
                            }),
                        ))
                    })
                    .when(!editing, |row| {
                        row.child(
                            ghost_button("video-title")
                                .label("Title")
                                .disabled(empty)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.commit_video_text(true, window, cx)
                                })),
                        )
                    }),
            )
            .child(div().text_color(rush.text_muted).child(if editing {
                "Editing caption"
            } else {
                "Add up to 3 s at the playhead"
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_1()
                    .children(p.captions.iter().enumerate().map(|(index, cue)| {
                        let at = cue.start;
                        let active = at <= v.position && v.position < cue.end;
                        h_flex()
                            .gap_1()
                            .flex_shrink_0()
                            .child(
                                v_flex()
                                    .id(piece_id("video-cue", index))
                                    .rounded(RADIUS_SM)
                                    .p_1()
                                    .min_w_0()
                                    .flex_1()
                                    .bg(if active {
                                        rush.accent_surface
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .cursor_pointer()
                                    .smooth()
                                    .transition_bg()
                                    .hover_bg(rush.fill)
                                    .active_bg(rush.selection)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.seek_video(at, cx);
                                        this.set_video_text(Some(index), window, cx);
                                    }))
                                    .child(div().text_color(rush.text_muted).child(time(at)))
                                    .child(cue.text.clone()),
                            )
                            .child(
                                action_icon(
                                    piece_id("remove-cue", index),
                                    KitIcon::Trash,
                                    "Remove caption",
                                )
                                .disabled(cue.locked)
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.edit_video(Edit::RemoveCaption { index }, cx)
                                    },
                                )),
                            )
                    }))
                    .children(p.titles.iter().enumerate().map(|(index, t)| {
                        self.layer_row(
                            t.start,
                            format!("Title · {}", t.text),
                            Edit::RemoveTitle { index },
                            rush,
                            cx,
                        )
                    }))
                    .children(p.overlays.iter().enumerate().map(|(index, o)| {
                        self.layer_row(
                            o.start,
                            format!("Layer · {}", file_name(&o.path)),
                            Edit::RemoveOverlay { index },
                            rush,
                            cx,
                        )
                    }))
                    .overflow_y_scrollbar(),
            )
            .into_any_element()
    }

    fn layer_row(
        &self,
        at: u64,
        label: String,
        op: Edit,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = match op {
            Edit::RemoveTitle { index } => format!("title-{index}"),
            Edit::RemoveOverlay { index } => format!("layer-{index}"),
            _ => unreachable!(),
        };
        h_flex()
            .flex_shrink_0()
            .child(
                div()
                    .id(piece_id("show", &key))
                    .rounded(RADIUS_SM)
                    .p_1()
                    .smooth()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.seek_video(at, cx))),
            )
            .child(
                action_icon(piece_id("remove", key), KitIcon::Trash, "Remove layer")
                    .on_click(cx.listener(move |this, _, _, cx| this.edit_video(op.clone(), cx))),
            )
            .into_any_element()
    }

    fn set_video_text(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let v = &mut self.video;
        let cue = index.and_then(|i| v.project.as_ref()?.captions.get(i));
        v.editing_cue = cue.map(|c| c.id.clone());
        if let Some(input) = &v.input {
            let value = cue.map(|c| c.text.clone()).unwrap_or_default();
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        cx.notify();
    }

    fn commit_video_text(&mut self, title: bool, window: &mut Window, cx: &mut Context<Self>) {
        let v = &self.video;
        let (Some(input), Some(p)) = (&v.input, &v.project) else {
            return;
        };
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let start = v.position;
        let end = (start + 90).min(p.frames());
        let op = if title {
            Edit::AddTitle { start, end, text }
        } else if let Some(index) = p
            .captions
            .iter()
            .position(|c| Some(&c.id) == v.editing_cue.as_ref())
        {
            Edit::SetCaption { index, text }
        } else {
            Edit::AddCaption { start, end, text }
        };
        self.edit_video(op, cx);
        if self.video.error.is_none() {
            self.set_video_text(None, window, cx);
        }
    }
}
