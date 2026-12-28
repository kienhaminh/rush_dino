use super::*;
use crate::theme::segmented;

impl FilePage {
    pub(super) fn video_inspector(
        &self,
        p: &Project,
        rush: RushTheme,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(index) = self.video.selected() else {
            return div().into_any_element();
        };
        let clip = &p.clips[index];
        let volume = clip.volume;
        let fade_ms = clip.fade_ms;
        let denoise = clip.denoise;
        let graded = (clip.exposure, clip.saturation, clip.contrast) == (-5., -5., 5.);
        let trim = |edge, frames| Edit::Trim {
            index,
            edge,
            frames,
        };
        let gain = |volume| Edit::SetAudio {
            index,
            volume,
            fade_ms,
            denoise,
        };
        let divider = || div().w_full().h(px(1.)).flex_shrink_0().bg(rush.hair);
        v_flex()
            .when(!compact, |col| {
                col.w(px(INSPECTOR_WIDTH))
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(rush.hair)
            })
            .when(compact, |col| col.flex_1().min_h_0())
            .px_4()
            .py_3()
            .gap_2()
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(crate::theme::tag(
                        format!("#{}", index + 1),
                        crate::theme::TagTone::Neutral,
                        &rush,
                    ))
                    .child(
                        section_heading(div())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(file_name(&clip.path).to_owned()),
                    ),
            )
            .when_some(
                crate::theme::meta_row(
                    [
                        format!("{:.2} s", clip.frames as f64 / 30.),
                        format!("{} frames", clip.frames),
                    ],
                    &rush,
                ),
                |col, meta| col.child(meta),
            )
            .child(divider())
            .child(section_heading(div()).child("Speed"))
            .child({
                let entity = cx.entity();
                segmented(
                    "video-speed",
                    &[(1.0, "1×"), (1.15, "1.15×"), (1.3, "1.3×"), (1.5, "1.5×")],
                    clip.speed,
                    &rush,
                    move |speed, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.edit_video(Edit::Speed { index, speed }, cx)
                        })
                    },
                )
                .fill(true)
            })
            .child(divider())
            .child(section_heading(div()).child("Trim (3 frames)"))
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().child("Start"))
                    .child(
                        self.edit_button("early-in", "−3", trim(Edge::Start, -3), cx)
                            .disabled(clip.source_us < (100_000. * clip.speed) as u64),
                    )
                    .child(
                        self.edit_button("late-in", "+3", trim(Edge::Start, 3), cx)
                            .disabled(clip.frames <= 3),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().child("End"))
                    .child(
                        self.edit_button("early-out", "−3", trim(Edge::End, -3), cx)
                            .disabled(clip.frames <= 3),
                    )
                    .child(
                        self.edit_button("late-out", "+3", trim(Edge::End, 3), cx)
                            .disabled(
                                clip.source_us.saturating_add(
                                    ((clip.frames as f64 + 3.) * clip.speed * 1e6 / 30.).round()
                                        as u64,
                                ) > clip.source_duration_us.saturating_add(1),
                            ),
                    ),
            )
            .child(divider())
            .child(section_heading(div()).child("Audio"))
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().child(format!("Gain  {:.0}%", volume * 100.)))
                    .child(self.edit_button("down-gain", "−", gain((volume - 0.1).max(0.)), cx))
                    .child(self.edit_button("up-gain", "+", gain((volume + 0.1).min(4.)), cx))
                    .child(
                        self.edit_button(
                            "mute-clip",
                            "Mute",
                            gain(if volume == 0. { 1. } else { 0. }),
                            cx,
                        )
                        .selected(volume == 0.)
                        .toggled(volume == 0.),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        self.edit_button(
                            "denoise",
                            "Denoise",
                            Edit::SetAudio {
                                index,
                                volume,
                                fade_ms,
                                denoise: !denoise,
                            },
                            cx,
                        )
                        .selected(denoise)
                        .toggled(denoise),
                    )
                    .child(
                        self.edit_button(
                            "fade",
                            "Fade 0.1 s",
                            Edit::SetAudio {
                                index,
                                volume,
                                fade_ms: if fade_ms == 100 { 0 } else { 100 },
                                denoise,
                            },
                            cx,
                        )
                        .selected(fade_ms == 100)
                        .toggled(fade_ms == 100),
                    ),
            )
            .child(divider())
            .child(section_heading(div()).child("Color"))
            .child(
                h_flex().child(
                    self.edit_button(
                        "video-grade",
                        "Talking Head",
                        Edit::SetGrade {
                            index,
                            exposure: if graded { 0. } else { -5. },
                            saturation: if graded { 0. } else { -5. },
                            contrast: if graded { 0. } else { 5. },
                        },
                        cx,
                    )
                    .selected(graded)
                    .toggled(graded)
                    .tooltip("Exposure −5, saturation −5, contrast +5"),
                ),
            )
            .when(retouch::offered(clip), |col| {
                col.child(divider())
                    .child(self.video_retouch(p, index, rush, cx))
            })
            .overflow_y_scrollbar()
            .into_any_element()
    }
}
