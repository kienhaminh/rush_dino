//! The panel at a file page's side: a canvas's properties, or an artifact window's chat thread
//! and version history.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::canvas::Panel;
use super::{FileKind, FilePage};
use crate::theme::{KeyboardStop as _, RushTheme, TypeScale as _, section_heading};

/// The side thread panel's width.
pub(super) const TEAM_WIDTH: f32 = 340.0;

impl FilePage {
    pub(super) fn has_artifact_thread(&self) -> bool {
        self.artifact.as_ref().is_some_and(|a| a.thread.is_some())
    }

    pub(super) fn has_thread_history(&self) -> bool {
        self.has_artifact_thread()
            && matches!(self.kind, FileKind::Doc | FileKind::Table | FileKind::Text)
            && crate::models::spaces::has_versions(&self.path)
            && !self.document.is_partial()
    }

    fn version_list(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let (versions, shown) = self.artifact_versions();
        if versions.is_empty() {
            return div()
                .px_4()
                .py_3()
                .type_size(crate::theme::TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Saved versions will appear here.")
                .into_any_element();
        }
        div()
            .id("artifact-versions")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .children(versions.iter().enumerate().map(|(ix, version)| {
                let selected = shown.map_or(ix == 0, |id| id == version.id);
                let label = super::document::version_label(version, self, cx);
                let id = version.id.clone();
                let row = h_flex()
                    .id(("artifact-revision", ix))
                    .w_full()
                    .keyboard_stop()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .type_size(crate::theme::TYPE_SECONDARY)
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children((ix == 0).then(|| {
                        crate::theme::tag("Current", crate::theme::TagTone::Neutral, &rush)
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.look_at_version(&id, cx)));
                crate::theme::pick_row(row, selected, &rush)
            }))
            .into_any_element()
    }

    pub(super) fn render_panel(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let properties = self.kind.holds_frames() && self.canvas_editor.panel == Panel::Properties;
        if !properties && let Some(chat) = self.artifact.as_ref().and_then(|a| a.thread.as_ref()) {
            let tabs = self.has_thread_history();
            let history = tabs && self.artifact.as_ref().is_some_and(|a| a.history);
            let page = cx.weak_entity();
            let header = if tabs {
                crate::theme::segmented_control(
                    "artifact-panel",
                    &[(false, "Thread"), (true, "History")],
                    history,
                    &rush,
                    move |history, _, cx| {
                        let _ = page.update(cx, |this, cx| {
                            if let Some(panel) = &mut this.artifact {
                                panel.history = history;
                            }
                            cx.notify();
                        });
                    },
                )
            } else {
                section_heading(div())
                    .text_color(rush.text)
                    .child("Thread")
                    .into_any_element()
            };
            let body = if history {
                self.version_list(rush, cx)
            } else {
                chat.clone().into_any_element()
            };
            return div()
                .size_full()
                .pr_2()
                .pb_2()
                .child(
                    v_flex()
                        .size_full()
                        .bg(rush.canvas)
                        .rounded(crate::theme::RADIUS_SHEET)
                        .overflow_hidden()
                        .border_1()
                        .border_color(rush.hair)
                        .child(
                            h_flex()
                                .h(px(44.))
                                .px_3()
                                .flex_none()
                                .items_center()
                                .border_b_1()
                                .border_color(rush.hair)
                                .child(header),
                        )
                        .child(div().flex_1().min_h_0().child(body)),
                )
                .into_any_element();
        }
        let content = if self.kind.holds_frames() {
            self.render_canvas_inspector(rush, window, cx)
                .into_any_element()
        } else {
            div().into_any_element()
        };
        div()
            .size_full()
            .border_l_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .child(content)
            .into_any_element()
    }
}
