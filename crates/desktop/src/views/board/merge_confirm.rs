//! The question before a pull request merges: how to merge, and the one button that does it.
//! Kept apart from the pull request dialog so each view leads with a single main action.
use gpui::{Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use gpui_component::{WindowExt as _, v_flex};
use serde_json::json;

use super::pull_request::Review;
use crate::theme::{self, ActiveRushTheme as _, TypeScale as _};

/// The merge question: how to merge, and the one button that does it.
pub(super) struct MergeConfirm {
    review: WeakEntity<Review>,
    url: String,
    head: String,
    base: String,
    sha: String,
    method: &'static str,
}

impl MergeConfirm {
    pub(super) fn new(
        review: WeakEntity<Review>,
        url: String,
        head: String,
        base: String,
        sha: String,
    ) -> Self {
        Self {
            review,
            url,
            head,
            base,
            sha,
            method: "merge",
        }
    }
}

impl Render for MergeConfirm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let entity = cx.entity();
        let methods = theme::segmented(
            "pr-method",
            &[
                ("merge", "Merge commit"),
                ("squash", "Squash"),
                ("rebase", "Rebase"),
            ],
            self.method,
            &rush,
            move |method, _, cx| {
                entity.update(cx, |view, cx| {
                    view.method = method;
                    cx.notify();
                })
            },
        )
        .fill(true);
        let short: String = self.sha.chars().take(7).collect();
        v_flex()
            .w_full()
            .gap_3()
            .child(
                div()
                    .prose_size(theme::TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child(format!(
                        "Merge {} into {} on GitHub, at commit {short}.",
                        self.head, self.base
                    )),
            )
            .child(theme::form_field("Merge method", methods, &rush))
            .child(
                theme::dialog_footer()
                    .child(
                        theme::ghost_button("pr-merge-cancel")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        theme::primary_button("pr-merge-confirm")
                            .label("Merge on GitHub")
                            .on_click(cx.listener(|view, _, window, cx| {
                                window.close_dialog(cx);
                                let body = json!({
                                    "url": view.url, "sha": view.sha,
                                    "base": view.base, "method": view.method,
                                });
                                let _ = view.review.update(cx, |review, cx| review.merge(body, cx));
                            })),
                    ),
            )
    }
}
