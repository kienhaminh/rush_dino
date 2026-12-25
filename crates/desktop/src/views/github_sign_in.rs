//! Signs the server's machine in to GitHub with the GitHub CLI's own sign-in: GitHub opens a
//! page that asks for a one-time code, the operator types the code shown here and approves.
//! RushDino then acts as that GitHub account for the pull requests of tasks and GitHub's
//! connector. Nothing is registered or kept in RushDino; the CLI keeps the sign-in.
use std::time::Duration;

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, IntoElement, ParentElement, Render,
    Styled, Task, Window, div,
};
use gpui_component::{WindowExt as _, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::json;

use crate::{
    client::ApiError,
    state::AppState,
    theme::{self, ActiveRushTheme as _, DotTone, TypeScale as _},
};

/// How often the dialog asks whether GitHub approved.
const POLL: Duration = Duration::from_secs(2);

/// Where a sign-in started from RushDino stands, as the server says.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SignIn {
    Waiting { code: String, url: String },
    SignedIn,
    Failed { reason: String },
}

/// The GitHub account the server acts as.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct GithubAccount {
    #[serde(default)]
    pub signed_in: bool,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub sign_in: Option<SignIn>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Starting,
    Waiting { code: String, url: String },
    SignedIn(Option<String>),
    Failed(String),
}

impl Status {
    /// What the server's answer to a poll means for the dialog: `None` while it still waits.
    fn after_poll(account: &GithubAccount) -> Option<Self> {
        if account.signed_in {
            return Some(Self::SignedIn(account.login.clone()));
        }
        match &account.sign_in {
            Some(SignIn::Failed { reason }) => Some(Self::Failed(reason.clone())),
            _ => None,
        }
    }
}

type OnSignedIn = Box<dyn FnOnce(&mut App)>;

pub struct GithubSignIn {
    app: Entity<AppState>,
    status: Status,
    poll: Option<Task<()>>,
    on_signed_in: Option<OnSignedIn>,
    /// Shows a fixture for screenshots and never asks the server.
    fixture: bool,
}

/// Opens the sign-in; `on_signed_in` runs once GitHub approved.
pub fn open(
    app: Entity<AppState>,
    on_signed_in: impl FnOnce(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|_| GithubSignIn {
        app,
        status: Status::Starting,
        poll: None,
        on_signed_in: Some(Box::new(on_signed_in)),
        fixture: false,
    });
    #[cfg(feature = "visual-snapshot")]
    if let Some(code) = snapshot::current() {
        view.update(cx, |view, _| {
            view.fixture = true;
            view.status = Status::Waiting {
                code,
                url: "https://github.com/login/device".to_owned(),
            };
        });
    }
    if !view.read(cx).fixture {
        view.update(cx, |view, cx| view.start(cx));
    }
    let closed = view.downgrade();
    window.open_dialog(cx, move |dialog, _, cx| {
        let closed = closed.clone();
        theme::dialog_frame(
            theme::titled(dialog, theme::dialog_title("Sign In to GitHub")),
            theme::DialogWidth::Medium,
            cx,
        )
        .close_button(false)
        .on_close(move |_, _, cx| {
            let _ = closed.update(cx, |view, cx| view.stop(cx));
        })
        .child(view.clone())
    });
}

impl GithubSignIn {
    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app.read(cx).api.clone() else {
            self.status = Status::Failed("Reconnect to the server and try again.".to_owned());
            cx.notify();
            return;
        };
        self.status = Status::Starting;
        let view = cx.weak_entity();
        cx.notify();
        self.app.update(cx, |app, cx| {
            let request = async move {
                api.post_json::<SignIn>("/api/github/sign-in", Some(&json!({})))
                    .await
            };
            app.spawn_tokio(cx, request, move |_, result, cx| {
                let _ = view.update(cx, |view, cx| view.started(result, cx));
            });
        });
    }

    fn started(&mut self, result: Result<SignIn, ApiError>, cx: &mut Context<Self>) {
        match result {
            Ok(SignIn::Waiting { code, url }) => {
                self.status = Status::Waiting { code, url };
                self.keep_polling(cx);
            }
            // Already signed in: the next poll names the account.
            Ok(SignIn::SignedIn) => self.check(cx),
            Ok(SignIn::Failed { reason }) => self.status = Status::Failed(reason),
            Err(err) => self.status = Status::Failed(theme::plain_reason(&err.message)),
        }
        cx.notify();
    }

    fn keep_polling(&mut self, cx: &mut Context<Self>) {
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let waiting = this
                    .update(cx, |view, cx| {
                        let waiting = matches!(view.status, Status::Waiting { .. });
                        if waiting {
                            view.check(cx);
                        }
                        waiting
                    })
                    .unwrap_or(false);
                if !waiting {
                    break;
                }
            }
        }));
    }

    /// Asks the server whether GitHub approved.
    fn check(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app.read(cx).api.clone() else {
            return;
        };
        let view = cx.weak_entity();
        self.app.update(cx, |app, cx| {
            let request = async move { api.get::<GithubAccount>("/api/github/account").await };
            app.spawn_tokio(cx, request, move |_, result, cx| {
                let Ok(account) = result else {
                    return;
                };
                let _ = view.update(cx, |view, cx| {
                    if let Some(status) = Status::after_poll(&account) {
                        view.finish(status, cx);
                    }
                });
            });
        });
    }

    fn finish(&mut self, status: Status, cx: &mut Context<Self>) {
        self.poll = None;
        if matches!(status, Status::SignedIn(_))
            && let Some(on_signed_in) = self.on_signed_in.take()
        {
            on_signed_in(cx);
        }
        self.status = status;
        cx.notify();
    }

    /// The dialog closed: a sign-in still waiting for its code stops.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.poll = None;
        if self.fixture || !matches!(self.status, Status::Waiting { .. }) {
            return;
        }
        let Some(api) = self.app.read(cx).api.clone() else {
            return;
        };
        self.app.update(cx, |app, cx| {
            let request = async move {
                api.send_json::<serde_json::Value>(
                    reqwest::Method::DELETE,
                    "/api/github/sign-in",
                    None,
                )
                .await
            };
            app.spawn_tokio(cx, request, |_, _, _| {});
        });
    }
}

const EXPLAINER: &str = "This signs in the GitHub CLI (gh) on the server's machine, and \
     RushDino uses that account. Nothing to set up in RushDino.";

impl Render for GithubSignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let body = v_flex().w_full().gap_3();
        let close = theme::cancel_button("github-sign-in-close")
            .on_click(|_, window, cx| window.close_dialog(cx));
        match &self.status {
            Status::Starting => body
                .child(theme::loading_line("Asking GitHub for a code…", &rush))
                .child(theme::dialog_footer().child(close)),
            Status::Waiting { code, url } => {
                let copied = code.clone();
                let copy = theme::action_icon("github-code-copy", KitIcon::Copy, "Copy code")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
                    });
                let app = self.app.clone();
                let page = url.clone();
                let code_to_copy = code.clone();
                body.child(
                    div()
                        .prose_size(theme::TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(
                            "Enter this code on GitHub and approve. Open GitHub copies it \
                             for you.",
                        ),
                )
                .child(theme::command_field(code.clone(), copy, &rush))
                .child(theme::loading_line("Waiting for GitHub…", &rush))
                .child(theme::note(EXPLAINER, &rush))
                .child(
                    theme::dialog_footer().child(close).child(
                        theme::primary_button("github-open")
                            .label("Open GitHub")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    code_to_copy.clone(),
                                ));
                                app.update(cx, |app, _| app.open_external_url(&page));
                            }),
                    ),
                )
            }
            Status::SignedIn(login) => body
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(theme::status_dot(DotTone::Ok, &rush))
                        .child(
                            div()
                                .type_size(theme::TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(match login {
                                    Some(login) => format!("Signed in to GitHub as {login}."),
                                    None => "Signed in to GitHub.".to_owned(),
                                }),
                        ),
                )
                .child(
                    theme::dialog_footer().child(
                        theme::secondary_button("github-done")
                            .label("Done")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                ),
            Status::Failed(reason) => body
                .child(theme::error_line(reason, &rush))
                .child(theme::note(EXPLAINER, &rush))
                .child(
                    theme::dialog_footer().child(close).child(
                        theme::retry_button("github-retry")
                            .on_click(cx.listener(|view, _, _, cx| view.start(cx))),
                    ),
                ),
        }
    }
}

#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    thread_local! {
        static CODE: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Shows this one-time code in every sign-in opened on this thread from now on, without a
    /// server; `None` clears it.
    pub fn set(code: Option<String>) {
        CODE.with(|c| *c.borrow_mut() = code);
    }

    pub(super) fn current() -> Option<String> {
        CODE.with(|c| c.borrow().clone())
    }
}

#[cfg(test)]
#[path = "github_sign_in_tests.rs"]
mod tests;
