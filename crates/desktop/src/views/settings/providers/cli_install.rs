//! Providers › CLIs: installs a coding agent CLI with its vendor's official script on the
//! machine the server runs on (`POST /api/providers/clis/:cli/install`, then `GET
//! /api/providers/clis/setup/:id` until it ends), then looks for CLIs again so the row reads
//! the CLI's own state. One install runs at a time. Install asks first, in a dialog that names
//! the script, where it comes from and where it runs; Sign in shows the command to run. Both
//! offer the vendor's own guide for doing it by hand.

use std::time::Duration;

use gpui::Context;
use serde::Deserialize;
use serde_json::json;

pub(crate) use crate::models::CliSignInSession;
use crate::models::CliProviderStatus;
use crate::views::settings::SettingsView;
use crate::views::settings::components::DotTone;

/// The dialog a CLI row opens, by the CLI's id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliDialog {
    /// Confirm installing it.
    Install(String),
    /// How to sign it in.
    SignIn(String),
}

/// The site an install command downloads its script from (`claude.ai`), if it names one.
pub(crate) fn script_host(command: &str) -> Option<&str> {
    command
        .split_whitespace()
        .find_map(|word| word.strip_prefix("https://"))
        .and_then(|rest| rest.split('/').next())
        .filter(|host| !host.is_empty())
}

/// How often a running install is read again.
pub const CLI_INSTALL_POLL: Duration = Duration::from_millis(1500);

/// One install the server runs, as `GET /api/providers/clis/setup/:id` reads it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliInstall {
    /// Empty until the server answers the start.
    pub id: String,
    pub cli: String,
    /// `running`, `done`, `failed` or `cancelled`.
    pub state: String,
    /// What it is doing now, or why it failed.
    #[serde(default)]
    pub message: Option<String>,
}

impl CliInstall {
    fn starting(cli: &str) -> Self {
        Self {
            id: String::new(),
            cli: cli.to_owned(),
            state: "running".to_owned(),
            message: None,
        }
    }

    fn failed(cli: &str, message: String) -> Self {
        Self {
            id: String::new(),
            cli: cli.to_owned(),
            state: "failed".to_owned(),
            message: Some(message),
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.state.as_str(), "done" | "failed" | "cancelled")
    }

    /// Still running, or done while CLIs are looked for again.
    pub fn busy(&self) -> bool {
        matches!(self.state.as_str(), "running" | "done")
    }
}

/// The install that speaks for `cli`'s row: one still running (or done, until the CLIs are looked
/// for again), even when a look at the CLIs already finds the binary its installer is still
/// setting up; a failed one while the CLI is still missing.
pub(crate) fn row_install<'a>(
    install: Option<&'a CliInstall>,
    cli: &CliProviderStatus,
) -> Option<&'a CliInstall> {
    install.filter(|install| {
        install.cli == cli.id && (install.busy() || cli.auth_state == "not_installed")
    })
}

/// How a CLI's row reads while its install runs or after it failed; `None` when the row should
/// read the CLI's own state again.
pub(crate) fn install_status(
    install: &CliInstall,
) -> Option<(DotTone, &'static str, Option<String>)> {
    match install.state.as_str() {
        "running" => Some((
            DotTone::Live,
            "Installing",
            install
                .message
                .clone()
                .or_else(|| Some("Starting the official installer".to_owned())),
        )),
        // The server found the binary; the row waits for the next look at the CLIs.
        "done" => Some((DotTone::Live, "Installing", Some("Checking it".to_owned()))),
        "failed" => Some((
            DotTone::Bad,
            "Install failed",
            install.message.as_deref().map(crate::theme::plain_reason),
        )),
        _ => None,
    }
}

impl SettingsView {
    /// Opens a CLI row's dialog.
    pub(crate) fn open_cli_dialog(&mut self, dialog: CliDialog, cx: &mut Context<Self>) {
        // A sign-in that already ended starts the dialog over, without its old error.
        if self.cli_sign_in.as_ref().is_some_and(|run| !run.running()) {
            self.cli_sign_in = None;
        }
        self.cli_dialog = Some(dialog);
        self.cli_command_copied = false;
        cx.notify();
    }

    /// Installs `cli` with its official script where the server runs.
    pub(crate) fn start_cli_install(&mut self, cli: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.cli_install.as_ref().is_some_and(CliInstall::busy) {
            return;
        }
        self.cli_install = Some(CliInstall::starting(&cli));
        self.cli_providers_feedback = None;
        cx.notify();
        let path = format!("/api/providers/clis/{cli}/install");
        self.spawn_api(
            cx,
            async move { api.post_json::<CliInstall>(&path, Some(&json!({}))).await },
            move |view, res, cx| match res {
                Ok(install) => view.apply_cli_install(install, cx),
                Err(err) => view.cli_install = Some(CliInstall::failed(&cli, err.message)),
            },
        );
    }

    /// Takes the server's latest reading of the install; once it is done, looks for CLIs again.
    fn apply_cli_install(&mut self, install: CliInstall, cx: &mut Context<Self>) {
        let ours = self
            .cli_install
            .as_ref()
            .is_some_and(|current| current.cli == install.cli);
        if !ours {
            return;
        }
        let state = install.state.clone();
        let id = install.id.clone();
        self.cli_install = Some(install);
        match state.as_str() {
            "running" => self.read_cli_install_later(id, cx),
            "done" => self.refresh_cli_providers_and_usage(cx),
            "cancelled" => self.cli_install = None,
            _ => {}
        }
    }

    fn read_cli_install_later(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!("/api/providers/clis/setup/{id}");
        self.spawn_api(
            cx,
            async move {
                tokio::time::sleep(CLI_INSTALL_POLL).await;
                api.get::<CliInstall>(&path).await
            },
            move |view, res, cx| {
                let still_ours = view
                    .cli_install
                    .as_ref()
                    .is_some_and(|install| install.id == id && !install.finished());
                if !still_ours {
                    return;
                }
                match res {
                    Ok(install) => view.apply_cli_install(install, cx),
                    Err(err) => {
                        if let Some(install) = view.cli_install.as_mut() {
                            install.state = "failed".to_owned();
                            install.message = Some(err.message);
                        }
                    }
                }
            },
        );
    }

    /// After CLIs were looked for again: a finished install hands its row back to the CLI.
    pub(crate) fn settle_cli_install(&mut self) {
        if self
            .cli_install
            .as_ref()
            .is_some_and(|install| install.state == "done")
        {
            self.cli_install = None;
        }
    }
}

/// Tells one sign-in started from a dialog from the next, so a late answer for one that was
/// closed never lands on a newer one for the same CLI.
static NEXT_SIGN_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A sign-in started from the CLI's dialog, while the dialog shows it.
pub(crate) struct CliSignIn {
    /// Which start this is; see `NEXT_SIGN_IN`.
    pub token: u64,
    pub cli: String,
    /// What the server last said; `None` while it starts.
    pub session: Option<CliSignInSession>,
    /// The field for the code a sign-in page gives back.
    pub code_input: gpui::Entity<gpui_component::input::InputState>,
    pub busy: bool,
    /// Why it could not start or go on.
    pub error: Option<String>,
}

impl CliSignIn {
    /// It started and has not ended.
    pub fn running(&self) -> bool {
        self.error.is_none() && self.session.as_ref().is_none_or(|s| !s.finished())
    }

    /// `session` is this run's: the one the server started for it, or its first answer.
    fn owns(&self, session: &CliSignInSession) -> bool {
        self.cli == session.cli && self.session.as_ref().is_none_or(|s| s.id == session.id)
    }
}

/// The sign-in dialog's main button: what it says, and whether it can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignInStep {
    /// Nothing started yet: Sign in.
    Start,
    /// Started; the person finishes on the page: Signing in…, off.
    Waiting,
    /// The page gave a code to paste back: Finish sign-in, on once one is typed.
    PasteCode { typed: bool },
    /// It ended without a sign-in: Try again.
    Retry,
}

impl SignInStep {
    pub fn of(run: Option<&CliSignIn>, typed: bool) -> Self {
        match run {
            None => Self::Start,
            Some(run) => Self::of_run(run.running(), run.session.as_ref(), run.busy, typed),
        }
    }

    /// For a run that exists: whether it is `running`, what the server last said, whether a
    /// call is on its way (`busy`) and whether a code is `typed`.
    pub fn of_run(
        running: bool,
        session: Option<&CliSignInSession>,
        busy: bool,
        typed: bool,
    ) -> Self {
        if !running {
            return Self::Retry;
        }
        match session {
            Some(s) if s.state == "waiting" && s.asks_for_code => Self::PasteCode {
                typed: typed && !busy,
            },
            _ => Self::Waiting,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Sign in",
            Self::Waiting => "Signing in…",
            Self::PasteCode { .. } => "Finish sign-in",
            Self::Retry => "Try again",
        }
    }

    pub fn enabled(self) -> bool {
        match self {
            Self::Start | Self::Retry => true,
            Self::Waiting => false,
            Self::PasteCode { typed } => typed,
        }
    }
}

/// A sign-in page is opened only when it is an https address.
pub(crate) fn openable_page(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some())
}

/// The host of a sign-in page, to say where to sign in.
pub(crate) fn page_host(url: &str) -> Option<String> {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
}

/// Why a sign-in ended without one, said plainly.
pub(crate) fn sign_in_failure(session: &CliSignInSession) -> Option<String> {
    match session.state.as_str() {
        "failed" => Some(
            session
                .message
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map_or_else(
                    || "Sign-in did not finish.".to_owned(),
                    crate::theme::plain_reason,
                ),
        ),
        "cancelled" => Some("Sign-in was stopped.".to_owned()),
        _ => None,
    }
}

impl SettingsView {
    /// Starts `cli`'s own sign-in where the server runs; the dialog shows how it goes.
    pub(crate) fn start_cli_sign_in(
        &mut self,
        cli: String,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.cli_sign_in.as_ref().is_some_and(CliSignIn::running) {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let generation = self.last_connection_generation;
        let token = NEXT_SIGN_IN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let code_input = gpui::AppContext::new(cx, |cx| {
            gpui_component::input::InputState::new(window, cx)
                .placeholder("Paste the code from the sign-in page")
        });
        self.cli_sign_in = Some(CliSignIn {
            token,
            cli: cli.clone(),
            session: None,
            code_input,
            busy: true,
            error: None,
        });
        cx.notify();
        let path = format!("/api/providers/clis/{cli}/sign-in");
        self.spawn_api(
            cx,
            async move {
                api.post_json::<CliSignInSession>(&path, Some(&json!({})))
                    .await
            },
            move |view, res, cx| {
                if view.last_connection_generation != generation {
                    return;
                }
                let Some(run) = view.cli_sign_in.as_mut().filter(|run| run.token == token) else {
                    // The dialog closed before the server answered: stop it there too, or it
                    // holds the CLI's one sign-in until it times out.
                    if let Ok(session) = res.as_ref()
                        && !session.finished()
                    {
                        view.cancel_cli_setup(&session.id.clone(), cx);
                    }
                    return;
                };
                run.busy = false;
                match res {
                    Ok(session) => view.apply_cli_sign_in(session, generation, cx),
                    Err(err) => run.error = Some(crate::theme::plain_reason(&err.message)),
                }
                cx.notify();
            },
        );
    }

    /// Takes the server's latest reading of the sign-in: opens its page the first time one
    /// shows, reads it again while it goes on, and once it is done closes the dialog and looks
    /// for CLIs again.
    fn apply_cli_sign_in(
        &mut self,
        session: CliSignInSession,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.cli_sign_in.as_mut().filter(|run| run.owns(&session)) else {
            return;
        };
        let first_page = session.url.clone().filter(|url| {
            openable_page(url) && run.session.as_ref().is_none_or(|s| s.url.is_none())
        });
        let (state, id, cli) = (
            session.state.clone(),
            session.id.clone(),
            session.cli.clone(),
        );
        run.session = Some(session);
        if let Some(url) = first_page {
            self.app_state
                .update(cx, |state, _| state.open_external_url(&url));
        }
        match state.as_str() {
            "done" => {
                self.cli_sign_in = None;
                if matches!(&self.cli_dialog, Some(CliDialog::SignIn(open)) if *open == cli) {
                    self.cli_dialog = None;
                }
                self.refresh_cli_providers_and_usage(cx);
                let name = self.cli_name(&cli);
                self.cli_providers_feedback = Some((format!("Signed in to {name}."), false));
                self.hide_note_later(|v| Some(&mut v.cli_providers_feedback), cx);
            }
            "running" | "waiting" => self.read_cli_sign_in_later(id, generation, cx),
            _ => {}
        }
        cx.notify();
    }

    fn read_cli_sign_in_later(&mut self, id: String, generation: u64, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!("/api/providers/clis/setup/{id}");
        self.spawn_api(
            cx,
            async move {
                tokio::time::sleep(CLI_INSTALL_POLL).await;
                api.get::<CliSignInSession>(&path).await
            },
            move |view, res, cx| {
                if view.last_connection_generation != generation {
                    return;
                }
                let still_ours = view.cli_sign_in.as_ref().is_some_and(|run| {
                    run.running() && run.session.as_ref().is_some_and(|s| s.id == id)
                });
                if !still_ours {
                    return;
                }
                if view.cli_sign_in.as_ref().is_some_and(|run| run.busy) {
                    // A pasted code is on its way; read again after it.
                    view.read_cli_sign_in_later(id, generation, cx);
                    return;
                }
                match res {
                    Ok(session) => view.apply_cli_sign_in(session, generation, cx),
                    // A blip on the way to the server; the sign-in goes on there.
                    Err(_) => view.read_cli_sign_in_later(id, generation, cx),
                }
            },
        );
    }

    /// Hands the CLI waiting in its sign-in the code the page showed.
    pub(crate) fn send_cli_sign_in_code(&mut self, cx: &mut Context<Self>) {
        let generation = self.last_connection_generation;
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(run) = self.cli_sign_in.as_mut() else {
            return;
        };
        let Some(session) = run.session.as_ref().filter(|s| s.state == "waiting") else {
            return;
        };
        let code = run.code_input.read(cx).value().trim().to_owned();
        if code.is_empty() || run.busy {
            return;
        }
        let id = session.id.clone();
        let path = format!("/api/providers/clis/setup/{id}/code");
        run.busy = true;
        run.error = None;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                api.post_json::<CliSignInSession>(&path, Some(&json!({ "code": code })))
                    .await
            },
            move |view, res, cx| {
                if view.last_connection_generation != generation {
                    return;
                }
                let Some(run) = view
                    .cli_sign_in
                    .as_mut()
                    .filter(|run| run.session.as_ref().is_some_and(|s| s.id == id))
                else {
                    return;
                };
                run.busy = false;
                match res {
                    // The poll already running picks up the rest; take what it says now.
                    Ok(session) if session.finished() => {
                        view.apply_cli_sign_in(session, generation, cx)
                    }
                    Ok(session) => run.session = Some(session),
                    Err(err) => run.error = Some(crate::theme::plain_reason(&err.message)),
                }
                cx.notify();
            },
        );
    }

    /// The dialog closed: a sign-in still going on stops on the server too.
    pub(crate) fn stop_cli_sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.cli_sign_in.take() else {
            return;
        };
        if !run.running() {
            return;
        }
        if let Some(session) = run.session {
            self.cancel_cli_setup(&session.id, cx);
        }
    }

    /// Stops a sign-in on the server.
    fn cancel_cli_setup(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!("/api/providers/clis/setup/{id}");
        self.spawn_api(
            cx,
            async move {
                api.send_json::<serde_json::Value>(reqwest::Method::DELETE, &path, None)
                    .await
            },
            |_, _, _| {},
        );
    }

    /// A CLI's name as the server reports it, else its id.
    pub(crate) fn cli_name(&self, id: &str) -> String {
        match &self.cli_providers {
            Some(Ok(clis)) => clis.iter().find(|c| c.id == id).map(|c| c.name.clone()),
            _ => None,
        }
        .unwrap_or_else(|| id.to_owned())
    }
}
