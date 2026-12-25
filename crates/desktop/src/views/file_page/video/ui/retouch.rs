use rushdino_video::{Clip, Retouch};

use super::super::retouch::Group;
use super::*;
use crate::theme::{CONTROL_HEIGHT, note, segmented, slider_row};

impl FilePage {
    /// The retouch of a clip: a light preset, then a slider for each tool.
    pub(super) fn video_retouch(
        &self,
        p: &Project,
        index: usize,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = &self.video.retouch;
        let clip = &p.clips[index];
        let retouch = panel.of(clip);
        let natural = retouch == Retouch::NATURAL;
        let same = p.clips.iter().all(|other| other.retouch == clip.retouch);
        let faceless = !retouch.is_off() && panel.faceless.contains(&clip.id);
        let entity = cx.entity();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .child(
                // As tall without Reset, which comes with the first move of a slider: nothing may
                // shift under the hand that holds it.
                h_flex()
                    .h(CONTROL_HEIGHT)
                    .child(section_heading(div()).flex_1().child("Retouch"))
                    .when(!retouch.is_off(), |row| {
                        row.child(self.retouch_button(
                            "retouch-reset",
                            "Reset",
                            index,
                            Retouch::default(),
                            cx,
                        ))
                    }),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        self.retouch_button(
                            "retouch-natural",
                            "Natural",
                            index,
                            if natural {
                                Retouch::default()
                            } else {
                                Retouch::NATURAL
                            },
                            cx,
                        )
                        .selected(natural)
                        .toggled(natural)
                        .tooltip("A light touch-up of the skin, eyes and teeth"),
                    )
                    .when(!same, |row| {
                        row.child(
                            ghost_button("retouch-all")
                                .label("Apply to All Clips")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    window.focus(&this.focus, cx);
                                    this.edit_retouch(Edit::RetouchAll { from: index }, cx);
                                })),
                        )
                    }),
            )
            .when(faceless, |col| {
                col.child(note(
                    "No face found in this clip, so it plays as filmed.",
                    &rush,
                ))
            })
            .child(
                segmented(
                    "retouch-group",
                    &[
                        (Group::Skin, "Skin"),
                        (Group::Features, "Features"),
                        (Group::Face, "Face"),
                    ],
                    panel.group,
                    &rush,
                    move |group, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.video.retouch.group = group;
                            cx.notify();
                        })
                    },
                )
                .fill(true),
            )
            .children(
                panel
                    .group
                    .tools()
                    .iter()
                    .filter_map(|tool| Some(slider_row(tool.name(), panel.slider(*tool)?, &rush))),
            )
            .into_any_element()
    }

    fn retouch_button(
        &self,
        id: &'static str,
        label: &'static str,
        index: usize,
        retouch: Retouch,
        cx: &mut Context<Self>,
    ) -> crate::theme::ThemeButton {
        ghost_button(id)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.set_retouch(index, retouch, cx);
            }))
    }
}

/// Faces are found by macOS. Elsewhere a project keeps the retouch it came with, and can lose it.
pub(super) fn offered(clip: &Clip) -> bool {
    cfg!(target_os = "macos") || !clip.retouch.is_off()
}
