//! A task's GitHub pull request, on the server that opened this dialog. It leads with what the
//! pull request does, its state, how big it is and Merge; checks, files, the conversation and
//! the review form open on demand. The server acts with its own GitHub sign-in and only on pull
//! requests linked to the task.
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement, Render, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, WindowExt as _, h_flex, input::TextareaState,
    scroll::ScrollableElement as _, text::TextViewStyle, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::{Value, json};

use super::merge_confirm::MergeConfirm;
use crate::{
    client::ApiClient,
    models::{PullDetail, PullEvent, PullLook, PullStage, pull_repo_and_number},
    state::AppState,
    theme::{self, ActiveRushTheme as _, DotTone, RushTheme, TypeScale as _},
};

#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// Shows this pull request (the server's detail answer) in every dialog opened on this
    /// thread from now on, without a server; `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

/// The longest a GitHub action may take before the dialog gives up waiting.
const ACTION_WAIT: Duration = Duration::from_secs(30);
/// Rows shown per list before "more on GitHub".
const MAX_CHECKS: usize = 12;
const MAX_FILES: usize = 20;
/// Everything above the footer scrolls past this height, so the footer stays in reach.
const BODY_MAX_HEIGHT: f32 = 480.0;
/// How much of the description the overview shows.
const LEDE_CHARS: usize = 280;

/// The dot that goes with a status's words.
pub(super) fn tone(look: PullLook) -> DotTone {
    match look {
        PullLook::Good => DotTone::Ok,
        PullLook::Running => DotTone::Live,
        PullLook::Attention => DotTone::Attention,
        PullLook::Bad => DotTone::Bad,
        PullLook::Quiet => DotTone::Idle,
    }
}

/// The icon of a pull request in this stage.
pub(super) fn stage_icon(stage: Option<PullStage>) -> KitIcon {
    match stage {
        Some(PullStage::Merged) => KitIcon::GitMerge,
        Some(PullStage::Closed) => KitIcon::GitPullRequestClosed,
        Some(PullStage::Draft) => KitIcon::GitPullRequestDraft,
        _ => KitIcon::GitPullRequest,
    }
}

fn check_tone(state: &str) -> DotTone {
    match state {
        "passing" => DotTone::Ok,
        "failing" => DotTone::Bad,
        "pending" => DotTone::Live,
        _ => DotTone::Idle,
    }
}

/// Failing checks first, then running ones, then the rest, each group in GitHub's order.
fn check_rank(state: &str) -> u8 {
    match state {
        "failing" => 0,
        "pending" => 1,
        _ => 2,
    }
}

fn local_time(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%b %-d, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    merged: bool,
    sha: String,
    note_saved: bool,
    evidence_saved: bool,
}

/// What every other action answers.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Done {
    #[serde(default)]
    note_saved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Approve,
    RequestChanges,
    Comment,
    Ready,
    UpdateBranch,
}

impl Action {
    fn path(self) -> &'static str {
        match self {
            Self::Approve | Self::RequestChanges => "review",
            Self::Comment => "comment",
            Self::Ready => "ready",
            Self::UpdateBranch => "update-branch",
        }
    }

    fn working(self) -> &'static str {
        match self {
            Self::Approve => "Approving on GitHub…",
            Self::RequestChanges => "Requesting changes on GitHub…",
            Self::Comment => "Commenting on GitHub…",
            Self::Ready => "Marking it ready for review…",
            Self::UpdateBranch => "Updating the branch on GitHub…",
        }
    }

    fn done(self) -> &'static str {
        match self {
            Self::Approve => "Approved on GitHub.",
            Self::RequestChanges => "Changes requested on GitHub.",
            Self::Comment => "Comment posted on GitHub.",
            Self::Ready => "Marked ready for review.",
            Self::UpdateBranch => "Branch updated with its base.",
        }
    }

    /// Why the action can't go without text, if it needs some.
    fn needs_text(self) -> Option<&'static str> {
        match self {
            Self::Comment => Some("Write a comment first."),
            Self::RequestChanges => Some("Say what should change first."),
            _ => None,
        }
    }

    /// Whether the action sends what was written in the reply box.
    fn uses_text(self) -> bool {
        matches!(self, Self::Approve | Self::RequestChanges | Self::Comment)
    }

    /// The request body; `text` is what was written in the reply box.
    fn body(self, url: &str, sha: &str, text: &str) -> Value {
        let mut body = match self {
            Self::Approve => json!({"url": url, "sha": sha, "event": "approve"}),
            Self::RequestChanges => json!({"url": url, "sha": sha, "event": "request_changes"}),
            Self::Comment => json!({"url": url}),
            Self::Ready => return json!({"url": url}),
            Self::UpdateBranch => return json!({"url": url, "sha": sha}),
        };
        if !text.is_empty() {
            body["body"] = json!(text);
        }
        body
    }
}

/// A part of the pull request shown only once opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Description,
    Checks,
    Changes,
    Conversation,
}

enum Status {
    Loading,
    Review(Box<PullDetail>),
    Merging,
    Failed(String),
    Done(Receipt),
}

pub(super) struct Review {
    app: Entity<AppState>,
    generation: u64,
    id: String,
    url: String,
    status: Status,
    /// Parts opened on demand.
    open: Vec<Part>,
    /// The review form is open.
    composing: bool,
    /// The review note or comment being written.
    reply: Entity<TextareaState>,
    /// Empty the reply box at the next render (it needs the window).
    clear_reply: bool,
    /// An action running on GitHub; the pull request stays on screen meanwhile.
    working: Option<Action>,
    /// What the last action did, or why it failed.
    outcome: Option<Result<String, String>>,
    markdown: Option<(RushTheme, TextViewStyle)>,
    /// Shows a fixture for screenshots: counts as connected and never asks the server.
    fixture: bool,
}

pub(super) fn open(
    app: Entity<AppState>,
    id: String,
    url: String,
    window: &mut Window,
    cx: &mut App,
) {
    let generation = app.read(cx).connection_generation;
    let reply = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder("Leave a comment or a review note…")
            .auto_grow(2, 8)
    });
    let title = match pull_repo_and_number(&url) {
        Some((_, number)) => format!("Pull Request #{number}"),
        None => "Pull Request".to_owned(),
    };
    let review = cx.new(|cx| {
        cx.observe(&app, |_: &mut Review, _, cx| cx.notify())
            .detach();
        Review {
            app,
            generation,
            id,
            url,
            status: Status::Loading,
            open: Vec::new(),
            composing: false,
            reply,
            clear_reply: false,
            working: None,
            outcome: None,
            markdown: None,
            fixture: false,
        }
    });
    #[cfg(feature = "visual-snapshot")]
    if let Some(pr) = snapshot::current().and_then(|f| serde_json::from_value(f).ok()) {
        review.update(cx, |view, _| {
            view.fixture = true;
            view.status = Status::Review(Box::new(pr));
        });
    }
    if !review.read(cx).fixture {
        review.update(cx, |view, cx| view.load(false, cx));
    }
    window.open_dialog(cx, move |dialog, _, cx| {
        let busy = review.read(cx).busy() && review.read(cx).connected(cx);
        theme::dialog_frame(
            theme::titled(dialog, theme::dialog_title(title.clone())),
            theme::DialogWidth::Large,
            cx,
        )
        .overlay_closable(false)
        .close_button(false)
        .keyboard(!busy)
        .child(review.clone())
    });
}

impl Review {
    fn connected(&self, cx: &App) -> bool {
        if self.fixture {
            return true;
        }
        let state = self.app.read(cx);
        state.connection_generation == self.generation
            && state.server_status.is_ready()
            && state.api.is_some()
    }

    fn busy(&self) -> bool {
        matches!(self.status, Status::Merging) || self.working.is_some()
    }

    fn path(&self) -> String {
        format!(
            "/api/tasks/{}/pull-request",
            ApiClient::path_segment(&self.id)
        )
    }

    /// Reads the pull request again. A `quiet` load keeps the one on screen until the new one
    /// arrives, and keeps it if the load fails.
    fn load(&mut self, quiet: bool, cx: &mut Context<Self>) {
        if !self.connected(cx) {
            self.status = Status::Failed("Reconnect to the server and refresh.".to_owned());
            cx.notify();
            return;
        }
        if self.busy() || matches!(self.status, Status::Done(_)) {
            return;
        }
        if pull_repo_and_number(&self.url).is_none() {
            self.status = Status::Failed("Expected a GitHub pull request link.".to_owned());
            cx.notify();
            return;
        }
        let Some(api) = self.app.read(cx).api.clone() else {
            return;
        };
        let quiet = quiet && matches!(self.status, Status::Review(_));
        if !quiet {
            self.status = Status::Loading;
        }
        let path = format!("{}?url={}", self.path(), ApiClient::path_segment(&self.url));
        let generation = self.generation;
        let id = self.id.clone();
        let review = cx.weak_entity();
        cx.notify();
        self.app.update(cx, |app, cx| {
            let request = async move { api.get::<PullDetail>(&path).await };
            app.spawn_tokio(cx, request, move |app, result, cx| {
                if app.connection_generation != generation {
                    return;
                }
                if matches!(&result, Ok(pr) if pr.merged) {
                    // Opening it records a merge done on GitHub.
                    app.refresh_work(cx);
                    app.refresh_board_task_notes(id, cx);
                }
                let _ = review.update(cx, |view, cx| {
                    match result {
                        Ok(pr) => view.status = Status::Review(Box::new(pr)),
                        Err(err) if quiet => {
                            view.outcome = Some(Err(theme::plain_reason(&err.message)))
                        }
                        Err(err) => view.status = Status::Failed(theme::plain_reason(&err.message)),
                    }
                    cx.notify();
                });
            });
        });
    }

    /// Runs `action` on GitHub, then reads the pull request again.
    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        let Status::Review(pr) = &self.status else {
            return;
        };
        if self.busy() || !self.connected(cx) {
            return;
        }
        let Some(api) = self.app.read(cx).api.clone() else {
            return;
        };
        let text = self.reply.read(cx).value().trim().to_owned();
        if let Some(reason) = action.needs_text().filter(|_| text.is_empty()) {
            self.outcome = Some(Err(reason.to_owned()));
            cx.notify();
            return;
        }
        let body = action.body(&self.url, &pr.sha, &text);
        let path = format!("{}/{}", self.path(), action.path());
        let generation = self.generation;
        let id = self.id.clone();
        let review = cx.weak_entity();
        self.working = Some(action);
        self.outcome = None;
        cx.notify();
        self.app.update(cx, |app, cx| {
            let request = async move {
                api.post_json_waiting::<Done>(&path, &body, ACTION_WAIT)
                    .await
            };
            app.spawn_tokio(cx, request, move |app, result, cx| {
                if app.connection_generation != generation {
                    return;
                }
                if result.is_ok() {
                    app.refresh_work(cx);
                    app.refresh_board_task_notes(id, cx);
                }
                let _ = review.update(cx, |view, cx| {
                    view.working = None;
                    view.outcome = Some(match result {
                        Ok(done) => {
                            view.clear_reply = action.uses_text();
                            view.composing &= !action.uses_text();
                            let mut said = action.done().to_owned();
                            if !done.note_saved {
                                said.push_str(" Task history could not be updated.");
                            }
                            Ok(said)
                        }
                        Err(err) => Err(theme::plain_reason(&err.message)),
                    });
                    view.load(true, cx);
                });
            });
        });
    }

    pub(super) fn merge(&mut self, body: Value, cx: &mut Context<Self>) {
        if self.busy() || !self.connected(cx) {
            return;
        }
        let Some(api) = self.app.read(cx).api.clone() else {
            return;
        };
        let path = format!("{}/merge", self.path());
        let generation = self.generation;
        let id = self.id.clone();
        let review = cx.weak_entity();
        self.status = Status::Merging;
        self.outcome = None;
        cx.notify();
        self.app.update(cx, |app, cx| {
            let request = async move {
                api.post_json_waiting::<Receipt>(&path, &body, Duration::from_secs(45))
                    .await
            };
            app.spawn_tokio(cx, request, move |app, result, cx| {
                if app.connection_generation != generation {
                    return;
                }
                let status = match result {
                    Ok(receipt) if receipt.merged => Status::Done(receipt),
                    Ok(_) => Status::Failed(
                        "GitHub did not confirm the merge. Try again to check the result.".into(),
                    ),
                    Err(err) => Status::Failed(theme::plain_reason(&err.message)),
                };
                if matches!(status, Status::Done(_)) {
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

    /// Asks how and whether to merge, in its own small dialog.
    fn confirm_merge(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Status::Review(pr) = &self.status else {
            return;
        };
        if pr.merge_blocked().is_some() || self.busy() || !self.connected(cx) {
            return;
        }
        let review = cx.weak_entity();
        let confirm = cx.new(|_| {
            MergeConfirm::new(
                review,
                self.url.clone(),
                pr.head.clone(),
                pr.base.clone(),
                pr.sha.clone(),
            )
        });
        let title = match pull_repo_and_number(&self.url) {
            Some((_, number)) => format!("Merge pull request #{number}?"),
            None => "Merge this pull request?".to_owned(),
        };
        window.open_dialog(cx, move |dialog, _, cx| {
            theme::dialog_frame(
                theme::titled(dialog, theme::dialog_title(title.clone())),
                theme::DialogWidth::Medium,
                cx,
            )
            .close_button(false)
            .child(confirm.clone())
        });
    }

    fn markdown_style(&mut self, rush: &RushTheme) -> TextViewStyle {
        if let Some((built_for, style)) = &self.markdown
            && built_for == rush
        {
            return style.clone();
        }
        let style = crate::views::chat::build_markdown_style(rush);
        self.markdown = Some((*rush, style.clone()));
        style
    }

    fn open_link(&self, url: String, cx: &mut Context<Self>) {
        self.app.update(cx, |s, _| s.open_external_url(&url));
    }

    fn is_open(&self, part: Part) -> bool {
        self.open.contains(&part)
    }

    fn toggle(&mut self, part: Part, cx: &mut Context<Self>) {
        if let Some(at) = self.open.iter().position(|open| *open == part) {
            self.open.remove(at);
        } else {
            self.open.push(part);
        }
        cx.notify();
    }

    /// The title with the way to GitHub, then where it goes and who opened it.
    fn heading(&self, pr: &PullDetail, rush: &RushTheme, cx: &mut Context<Self>) -> gpui::Div {
        let url = self.url.clone();
        let repo = pull_repo_and_number(&self.url).map(|(repo, _)| repo);
        let author = pr.status.as_ref().and_then(|s| s.author.clone());
        v_flex()
            .w_full()
            .gap_1()
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pt_0p5()
                            .child(theme::detail_heading(pr.title.clone(), rush)),
                    )
                    .child(
                        theme::action_icon("pr-refresh", KitIcon::RotateCw, "Check GitHub again")
                            .disabled(self.busy())
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.outcome = None;
                                view.load(true, cx);
                            })),
                    )
                    .child(
                        theme::action_icon("pr-open", KitIcon::ExternalLink, "Open on GitHub")
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.open_link(url.clone(), cx)),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_0p5()
                    .type_size(theme::TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .children(repo)
                    .child(format!("{} → {}", pr.head, pr.base))
                    .children(author.map(|author| format!("by {author}"))),
            )
    }

    /// Where the pull request stands in one line; when merging waits, why, beside the action
    /// that clears it if RushDino can do that.
    fn standing(&self, pr: &PullDetail, rush: &RushTheme, cx: &mut Context<Self>) -> gpui::Div {
        let summary = pr.status.as_ref().map(|status| {
            let (label, look) = status.summary();
            (label, tone(look))
        });
        let open = !pr.merged && pr.state == "open";
        let reason = pr.merge_blocked().filter(|_| open);
        let fix = if !open || !pr.supports_review() {
            None
        } else if pr.draft {
            Some(("pr-ready", "Ready for Review", Action::Ready))
        } else if pr.mergeable_state == "behind" {
            Some(("pr-update", "Update Branch", Action::UpdateBranch))
        } else {
            None
        };
        h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .when_some(summary, |this, (label, tone)| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .type_size(theme::TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(theme::status_dot(tone, rush))
                                .child(label),
                        )
                    })
                    .when_some(reason, |this, reason| {
                        this.child(
                            div()
                                .type_size(theme::TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(reason),
                        )
                    }),
            )
            .when_some(fix, |row, (id, label, action)| {
                row.child(
                    theme::secondary_button(id)
                        .label(label)
                        .loading(self.working == Some(action))
                        .disabled(self.busy())
                        .on_click(cx.listener(move |view, _, _, cx| view.act(action, cx))),
                )
            })
    }

    /// What the pull request does: its first paragraph, the rest on demand.
    fn description(
        &mut self,
        pr: &PullDetail,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (lede, more) = pr.lede(LEDE_CHARS);
        if lede.is_empty() {
            return None;
        }
        let open = self.is_open(Part::Description);
        let text = if open { pr.description() } else { lede };
        let style = self.markdown_style(rush);
        Some(
            v_flex()
                .w_full()
                .gap_1()
                .items_start()
                .child(
                    div()
                        .w_full()
                        .prose_size(theme::TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(crate::content_render::markdown::render_markdown(
                            if open { "pr-description" } else { "pr-lede" }.into(),
                            &text,
                            *rush,
                            style,
                        )),
                )
                .when(more, |this| {
                    // A link in the text's own column, so it lines up with the paragraph.
                    this.child(
                        div()
                            .id("pr-description-toggle")
                            .cursor_pointer()
                            .type_size(theme::TYPE_MICRO)
                            .text_color(rush.accent_text)
                            .hover(|s| s.underline())
                            .child(if open {
                                "Show Less"
                            } else {
                                "Show Full Description"
                            })
                            .on_click(
                                cx.listener(|view, _, _, cx| view.toggle(Part::Description, cx)),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    /// Checks, changes and conversation as rows that sum each up and open on demand.
    fn parts(&self, pr: &PullDetail, rush: &RushTheme, cx: &mut Context<Self>) -> gpui::Div {
        // A row and what it opens, in one column so the opening part pushes only what follows.
        let part = |row: theme::SmoothDiv, opened: theme::Reveal| {
            v_flex().w_full().child(row).child(opened)
        };
        let mut parts = v_flex().w_full().gap_0p5();
        if let Some((summary, look)) = pr.checks_summary() {
            let open = self.is_open(Part::Checks);
            parts = parts.child(part(
                theme::disclosure_row(
                    "pr-part-checks",
                    "Checks",
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(theme::status_dot(tone(look), rush))
                        .child(summary),
                    open,
                    rush,
                )
                .on_click(cx.listener(|view, _, _, cx| view.toggle(Part::Checks, cx))),
                theme::reveal("pr-checks", open, self.checks(pr, rush, cx)),
            ));
        }
        if pr.changed_files > 0 || !pr.files.is_empty() {
            let open = self.is_open(Part::Changes);
            let files = pr.changed_files.max(pr.files.len() as u64);
            parts = parts.child(part(
                theme::disclosure_row(
                    "pr-part-changes",
                    "Changes",
                    h_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_color(rush.success)
                                .child(format!("+{}", pr.additions)),
                        )
                        .child(
                            div()
                                .text_color(rush.danger)
                                .child(format!("−{}", pr.deletions)),
                        )
                        .child(format!(
                            "in {files} {}",
                            if files == 1 { "file" } else { "files" }
                        )),
                    open,
                    rush,
                )
                .on_click(cx.listener(|view, _, _, cx| view.toggle(Part::Changes, cx))),
                theme::reveal("pr-changes", open, files_list(pr, rush)),
            ));
        }
        if let Some(summary) = pr.conversation_summary() {
            let open = self.is_open(Part::Conversation);
            parts = parts.child(part(
                theme::disclosure_row("pr-part-conversation", "Conversation", summary, open, rush)
                    .on_click(cx.listener(|view, _, _, cx| view.toggle(Part::Conversation, cx))),
                theme::reveal(
                    "pr-conversation",
                    open,
                    v_flex()
                        .w_full()
                        .pl(theme::DISCLOSURE_INSET)
                        .pt_1()
                        .pb_2()
                        .gap_3()
                        .children(
                            pr.conversation()
                                .into_iter()
                                .map(|event| event_row(event, rush)),
                        ),
                ),
            ));
        }
        parts
    }

    fn checks(&self, pr: &PullDetail, rush: &RushTheme, cx: &mut Context<Self>) -> gpui::Div {
        let mut checks: Vec<_> = pr.check_runs.iter().collect();
        checks.sort_by_key(|check| check_rank(&check.state));
        let more = checks.len().saturating_sub(MAX_CHECKS);
        v_flex()
            .w_full()
            .pl(theme::DISCLOSURE_INSET)
            .pt_0p5()
            .pb_2()
            .gap_1()
            .children(
                checks
                    .into_iter()
                    .take(MAX_CHECKS)
                    .enumerate()
                    .map(|(i, check)| {
                        let row = h_flex()
                            .id(("pr-check", i))
                            .w_full()
                            .gap_2()
                            .items_center()
                            .type_size(theme::TYPE_MICRO)
                            .text_color(rush.text)
                            .child(theme::status_dot(check_tone(&check.state), rush))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(check.name.clone()),
                            );
                        match check.url.clone() {
                            Some(url) => {
                                row.cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.open_link(url.clone(), cx)
                                    }))
                            }
                            None => row,
                        }
                    }),
            )
            .when(more > 0, |list| {
                list.child(theme::note(format!("{more} more on GitHub"), rush))
            })
    }

    /// The review form, opened from Review…: a note, then Comment, Request changes and
    /// Approve where GitHub allows them.
    fn composer(&self, pr: &PullDetail, rush: &RushTheme, cx: &mut Context<Self>) -> gpui::Div {
        let busy = self.busy();
        let open = matches!(
            pr.status.as_ref().and_then(|s| s.stage),
            Some(PullStage::Open | PullStage::Draft)
        );
        let own = open && pr.status.as_ref().is_some_and(|s| s.yours) && !pr.can_review;
        let button = |id: &'static str, label: &'static str, action: Action| {
            theme::secondary_button(id)
                .label(label)
                .loading(self.working == Some(action))
                .disabled(busy)
                .on_click(cx.listener(move |view, _, _, cx| view.act(action, cx)))
        };
        let mut actions = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .justify_end()
            .child(
                theme::cancel_button("pr-review-cancel")
                    .disabled(busy)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.composing = false;
                        cx.notify();
                    })),
            )
            .child(button("pr-comment", "Comment", Action::Comment));
        if pr.can_review {
            actions = actions
                .child(button(
                    "pr-changes",
                    "Request Changes",
                    Action::RequestChanges,
                ))
                .child(button("pr-approve", "Approve", Action::Approve));
        }
        v_flex()
            .w_full()
            .gap_2()
            .child(theme::form_label("Your review", rush))
            .when(own, |this| {
                this.child(theme::note(
                    format!(
                        "GitHub doesn't let {} approve or request changes on its own pull request. \
                         You can comment or merge.",
                        if pr.viewer.is_empty() {
                            "this account"
                        } else {
                            pr.viewer.as_str()
                        }
                    ),
                    rush,
                ))
            })
            .child(theme::field_area(&self.reply, rush))
            .child(actions)
    }

    fn outcome_line(&self, rush: &RushTheme) -> Option<gpui::AnyElement> {
        if let Some(action) = self.working {
            return Some(theme::loading_line(action.working(), rush).into_any_element());
        }
        match self.outcome.as_ref()? {
            Ok(said) => Some(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .type_size(theme::TYPE_MICRO)
                    .text_color(rush.success)
                    .child(
                        Icon::new(KitIcon::CircleCheck)
                            .size(theme::ICON_MD)
                            .text_color(rush.success),
                    )
                    .child(said.clone())
                    .into_any_element(),
            ),
            Err(reason) => Some(theme::error_line(reason, rush).into_any_element()),
        }
    }
}

fn files_list(pr: &PullDetail, rush: &RushTheme) -> gpui::Div {
    let total = (pr.changed_files as usize).max(pr.files.len());
    let more = total.saturating_sub(MAX_FILES.min(pr.files.len()));
    v_flex()
        .w_full()
        .pl(theme::DISCLOSURE_INSET)
        .pt_0p5()
        .pb_2()
        .gap_1()
        .children(pr.files.iter().take(MAX_FILES).map(|file| {
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .type_size(theme::TYPE_MICRO)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(crate::fonts::MONO_FONT_FAMILY)
                        .text_color(rush.text)
                        .child(file.path.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rush.success)
                        .child(format!("+{}", file.additions)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rush.danger)
                        .child(format!("−{}", file.deletions)),
                )
        }))
        .when(more > 0, |list| {
            list.child(theme::note(format!("{more} more on GitHub"), rush))
        })
}

fn event_row(event: PullEvent, rush: &RushTheme) -> gpui::Div {
    let tone = match event.verb {
        "approved" => Some(DotTone::Ok),
        "requested changes" => Some(DotTone::Attention),
        _ => None,
    };
    let when = local_time(&event.at);
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .type_size(theme::TYPE_MICRO)
                .text_color(rush.text_muted)
                .when_some(tone, |row, tone| row.child(theme::status_dot(tone, rush)))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child(event.author),
                )
                .child(event.verb)
                .when(!when.is_empty(), |row| row.child(when)),
        )
        .when(!event.body.is_empty(), |this| {
            this.child(
                div()
                    .w_full()
                    .prose_size(theme::TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child(event.body),
            )
        })
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if std::mem::take(&mut self.clear_reply) {
            self.reply
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        let connected = self.connected(cx);
        let busy = connected && self.busy();
        let content = v_flex()
            .w_full()
            .gap_4()
            .type_size(theme::TYPE_SECONDARY)
            .text_color(rush.text);
        let mut footer = theme::dialog_footer().child(
            theme::secondary_button("pr-cancel")
                .label("Close")
                .disabled(busy)
                .on_click(|_, window, cx| window.close_dialog(cx)),
        );
        if !connected {
            return content
                .child(theme::error_line(
                    "The server connection changed. Close this dialog and reopen it from the task.",
                    &rush,
                ))
                .child(footer);
        }
        let pr = match &self.status {
            Status::Loading => {
                return content
                    .child(theme::loading_line("Checking GitHub…", &rush))
                    .child(footer);
            }
            Status::Merging => {
                return content
                    .child(theme::loading_line("Merging on GitHub…", &rush))
                    .child(footer);
            }
            Status::Failed(message) => {
                return content.child(theme::error_line(message, &rush)).child(
                    footer.child(
                        theme::retry_button("pr-retry")
                            .on_click(cx.listener(|view, _, _, cx| view.load(false, cx))),
                    ),
                );
            }
            Status::Done(receipt) => {
                let short: String = receipt.sha.chars().take(7).collect();
                let mut done = content.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(theme::status_dot(DotTone::Ok, &rush))
                        .child(format!("Merged on GitHub at {short}.")),
                );
                if !receipt.evidence_saved {
                    done = done.child(theme::error_line(
                        "Task evidence could not be updated. Reopen the pull request to refresh it.",
                        &rush,
                    ));
                }
                if !receipt.note_saved {
                    done = done.child(theme::error_line(
                        "The merge event could not be saved to task history.",
                        &rush,
                    ));
                }
                return done.child(footer);
            }
            Status::Review(pr) => pr.clone(),
        };

        let active = !pr.merged && pr.state == "open";
        let mut body = v_flex()
            .w_full()
            .gap_4()
            .child(self.heading(&pr, &rush, cx))
            .child(self.standing(&pr, &rush, cx))
            .children(self.description(&pr, &rush, cx))
            .child(self.parts(&pr, &rush, cx));
        if self.composing {
            body = body.child(self.composer(&pr, &rush, cx));
        }
        body = body.children(self.outcome_line(&rush));

        if active && pr.supports_review() && !self.composing {
            let reply = self.reply.clone();
            footer = footer.child(
                theme::secondary_button("pr-review")
                    .label("Review…")
                    .disabled(busy)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.composing = true;
                        view.outcome = None;
                        window.focus(&reply.focus_handle(cx), cx);
                        cx.notify();
                    })),
            );
        }
        if pr.merge_blocked().is_none() {
            footer = footer.child(
                theme::primary_button("pr-merge")
                    .label("Merge…")
                    .disabled(busy)
                    .on_click(cx.listener(|view, _, window, cx| view.confirm_merge(window, cx))),
            );
        }
        content
            .child(
                div()
                    .id("pr-body")
                    .w_full()
                    .max_h(px(BODY_MAX_HEIGHT))
                    .overflow_y_scrollbar()
                    .child(body.pr_2()),
            )
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_send_what_the_server_expects() {
        let sha = "a".repeat(40);
        assert_eq!(
            Action::Approve.body("u", &sha, ""),
            json!({"url": "u", "sha": sha, "event": "approve"})
        );
        assert_eq!(
            Action::RequestChanges.body("u", &sha, "Rename it"),
            json!({"url": "u", "sha": sha, "event": "request_changes", "body": "Rename it"})
        );
        assert_eq!(
            Action::Comment.body("u", &sha, "Hi"),
            json!({"url": "u", "body": "Hi"})
        );
        assert_eq!(
            Action::Ready.body("u", &sha, "ignored"),
            json!({"url": "u"})
        );
        assert_eq!(
            Action::UpdateBranch.body("u", &sha, "ignored"),
            json!({"url": "u", "sha": sha})
        );
        assert!(Action::Comment.needs_text().is_some());
        assert!(Action::RequestChanges.needs_text().is_some());
        assert!(Action::Approve.needs_text().is_none());
    }
}
