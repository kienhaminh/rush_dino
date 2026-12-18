//! Review a task's GitHub pull request on the server that opened this dialog.
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div,
};
use gpui_component::{Disableable as _, WindowExt as _, h_flex, v_flex};
use serde::Deserialize;
use serde_json::json;

use crate::{
    client::ApiClient,
    state::AppState,
    theme::{self, ActiveRushTheme as _, TypeScale as _},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    title: String,
    head: String,
    base: String,
    sha: String,
    state: String,
    draft: bool,
    merged: bool,
    mergeable: Option<bool>,
    mergeable_state: String,
}

impl Pull {
    fn blocked(&self) -> Option<&'static str> {
        if self.merged {
            Some("Already merged on GitHub.")
        } else if self.state != "open" {
            Some("This pull request is closed.")
        } else if self.draft {
            Some("Mark the draft ready for review on GitHub.")
        } else if self.mergeable == Some(false) {
            Some("Resolve conflicts on GitHub before merging.")
        } else if self.mergeable.is_none() || self.mergeable_state == "unknown" {
            Some("GitHub is checking this pull request. Try again in a moment.")
        } else if self.mergeable_state != "clean" {
            Some("Check reviews, branch rules and required checks on GitHub, then refresh.")
        } else {
            None
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    merged: bool,
    sha: String,
    note_saved: bool,
    evidence_saved: bool,
}

enum Status {
    Loading,
    Review(Pull),
    Merging,
    Failed(String),
    Done(Receipt),
}

struct Review {
    app: Entity<AppState>,
    generation: u64,
    id: String,
    url: String,
    method: &'static str,
    status: Status,
}

pub(super) fn open(
    app: Entity<AppState>,
    id: String,
    url: String,
    window: &mut Window,
    cx: &mut App,
) {
    let generation = app.read(cx).connection_generation;
    let review = cx.new(|cx| {
        cx.observe(&app, |_: &mut Review, _, cx| cx.notify())
            .detach();
        Review {
            app,
            generation,
            id,
            url,
            method: "merge",
            status: Status::Loading,
        }
    });
    review.update(cx, |view, cx| view.request(None, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        let busy =
            matches!(review.read(cx).status, Status::Merging) && review.read(cx).connected(cx);
        theme::dialog_frame(
            dialog.title(theme::dialog_title("Review pull request")),
            theme::DialogWidth::Large,
            cx,
        )
        .overlay_closable(false)
        .close_button(!busy)
        .keyboard(!busy)
        .child(review.clone())
    });
}

impl Review {
    fn connected(&self, cx: &App) -> bool {
        let state = self.app.read(cx);
        state.connection_generation == self.generation
            && state.server_status.is_ready()
            && state.api.is_some()
    }

    fn request(&mut self, body: Option<serde_json::Value>, cx: &mut Context<Self>) {
        if !self.connected(cx) {
            self.status = Status::Failed("Reconnect to the server and refresh.".to_owned());
            cx.notify();
            return;
        }
        if matches!(self.status, Status::Merging | Status::Done(_)) {
            return;
        }
        if !self.url.starts_with("https://github.com/") {
            self.status = Status::Failed("Expected a GitHub pull request URL.".to_owned());
            cx.notify();
            return;
        }
        let Some(api) = self.app.read(cx).api.clone() else {
            return;
        };
        let path = format!(
            "/api/tasks/{}/pull-request",
            ApiClient::path_segment(&self.id)
        );
        let url = ApiClient::path_segment(&self.url);
        let generation = self.generation;
        let id = self.id.clone();
        let review = cx.weak_entity();
        self.status = if body.is_some() {
            Status::Merging
        } else {
            Status::Loading
        };
        cx.notify();
        self.app.update(cx, |app, cx| {
            let request = async move {
                let Some(body) = body else {
                    return api
                        .get::<Pull>(&format!("{path}?url={url}"))
                        .await
                        .map(Status::Review);
                };
                let receipt = api
                    .post_json_waiting::<Receipt>(
                        &format!("{path}/merge"),
                        &body,
                        Duration::from_secs(45),
                    )
                    .await?;
                Ok(if receipt.merged {
                    Status::Done(receipt)
                } else {
                    Status::Failed(
                        "GitHub did not confirm the merge. Try again to check the result.".into(),
                    )
                })
            };
            app.spawn_tokio(cx, request, move |app, result, cx| {
                if app.connection_generation != generation {
                    return;
                }
                let status =
                    result.unwrap_or_else(|err| Status::Failed(theme::plain_reason(&err.message)));
                if matches!(&status, Status::Done(_))
                    || matches!(&status, Status::Review(pr) if pr.merged)
                {
                    app.refresh_work(cx);
                    app.refresh_board_task_notes(id, cx);
                }
                let _ = review.update(cx, |view, cx| {
                    view.status = status;
                    cx.notify();
                });
            });
        });
    }

    fn confirm(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Status::Review(pr) = &self.status else {
            return;
        };
        if pr.blocked().is_some() || !self.connected(cx) {
            return;
        }
        let body = json!({"url":self.url, "sha":pr.sha, "base":pr.base, "method":self.method});
        let entity = cx.entity();
        theme::confirm_dialog(
            theme::Confirm {
                title: "Merge this pull request?".into(),
                body: format!(
                    "{}\n\nApply {} to {} using {}. This updates the branch on GitHub.",
                    self.url, pr.sha, pr.base, self.method
                )
                .into(),
                action: "Merge on GitHub".into(),
                destructive: true,
            },
            move |_, cx| entity.update(cx, |view, cx| view.request(Some(body.clone()), cx)),
            window,
            cx,
        );
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let connected = self.connected(cx);
        let busy = connected && matches!(self.status, Status::Merging);
        let mut content = v_flex()
            .w_full()
            .gap_3()
            .type_size(theme::TYPE_SECONDARY)
            .text_color(rush.text);
        let mut footer = theme::dialog_footer().child(
            theme::ghost_action("pr-cancel")
                .label(if matches!(self.status, Status::Done(_)) || !connected {
                    "Close"
                } else {
                    "Cancel"
                })
                .disabled(busy)
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        if !connected {
            return content
                .child(theme::error_line(
                    "The server connection changed. Close this review and reopen it from the task.",
                    &rush,
                ))
                .child(footer);
        }
        if matches!(self.status, Status::Review(_) | Status::Failed(_)) {
            footer = footer.child(
                theme::retry_action("pr-refresh")
                    .on_click(cx.listener(|view, _, _, cx| view.request(None, cx))),
            );
        }
        match &self.status {
            Status::Loading => {
                content = content.child(theme::loading_line("Checking GitHub…", &rush))
            }
            Status::Merging => {
                content = content.child(theme::loading_line("Merging on GitHub…", &rush))
            }
            Status::Failed(message) => content = content.child(theme::error_line(message, &rush)),
            Status::Done(receipt) => {
                content = content.child(format!("Merged on GitHub at {}", receipt.sha));
                if !receipt.evidence_saved {
                    content = content.child(theme::error_line(
                        "Task evidence could not be updated. Reopen the review to refresh it.",
                        &rush,
                    ));
                }
                if !receipt.note_saved {
                    content = content.child(theme::error_line(
                        "The merge event could not be saved to task history.",
                        &rush,
                    ));
                }
            }
            Status::Review(pr) => {
                let url = self.url.clone();
                content = content
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(url.clone()))
                            .child(
                                theme::secondary_button("pr-open")
                                    .label("Review on GitHub")
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.app.update(cx, |s, _| s.open_external_url(&url))
                                    })),
                            ),
                    )
                    .child(theme::section_heading(div()).child(pr.title.clone()))
                    .child(format!("{} → {}", pr.head, pr.base))
                    .child(theme::form_field(
                        "Head commit",
                        div()
                            .font_family(crate::fonts::MONO_FONT_FAMILY)
                            .child(pr.sha.clone()),
                        &rush,
                    ));
                if let Some(reason) = pr.blocked() {
                    content = content.child(div().text_color(rush.text_subtle).child(reason));
                } else {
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
                    .fill(true)
                    .size(theme::ControlSize::Md);
                    content = content.child(theme::form_field("Merge method", methods, &rush));
                    footer = footer.child(
                        theme::primary_action("pr-merge")
                            .label("Merge…")
                            .on_click(cx.listener(|view, _, window, cx| view.confirm(window, cx))),
                    );
                }
            }
        }
        content.child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_action_requires_an_open_clean_review() {
        let response = json!({
            "title":"Fix", "head":"fix", "base":"main", "sha":"a".repeat(40),
            "state":"open", "draft":false, "merged":false,
            "mergeable":true, "mergeableState":"clean"
        });
        let pull = |value| serde_json::from_value::<Pull>(value).unwrap();
        assert!(pull(response.clone()).blocked().is_none());
        for (key, value) in [
            ("mergeable", json!(null)),
            ("mergeable", json!(false)),
            ("mergeableState", json!("blocked")),
            ("draft", json!(true)),
            ("merged", json!(true)),
            ("state", json!("closed")),
        ] {
            let mut changed = response.clone();
            changed[key] = value;
            assert!(pull(changed).blocked().is_some(), "{key}");
        }
    }
}
