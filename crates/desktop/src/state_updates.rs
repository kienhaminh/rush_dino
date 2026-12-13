//! Updates as the app sees them: fetching the server's update status and the latest releases
//! (at launch, after each connect, hourly), the server actions both Settings › Server and the
//! footer popover use, and the desktop's own update action. The decisions are
//! [`crate::updates::decide`]; the drawing is `shell::updates`.

use gpui::{ClipboardItem, Context};

use super::{AppState, ServerKind, ServerStatus};
use crate::client::backend::CompatIssue;
use crate::models::UpdateMode;
use crate::models::agents::AgentMood;
use crate::updates::app_action::{self, HttpsTransport, Outcome};
use crate::updates::decide::{Action, Inputs, UpdateView, placement_for, present};
use crate::updates::releases::RELEASES_PAGE;
use crate::updates::{AppPhase, REFRESH_EVERY, app_version};

impl AppState {
    /// This desktop started the server itself, so the two update as one.
    pub fn server_is_app_bound(&self) -> bool {
        self.backend.as_ref().is_some_and(|b| b.is_app_bound())
    }

    /// Why the app and the server cannot talk, when the connection failed for that reason.
    pub fn compat_issue(&self) -> Option<CompatIssue> {
        match &self.server_status {
            ServerStatus::Error(message) => CompatIssue::from_message(message),
            _ => None,
        }
    }

    /// The one primary action for a connection blocked by `issue`, for the connection error page.
    pub fn compat_button(&self, issue: CompatIssue) -> Option<crate::updates::decide::ButtonSpec> {
        let mut inputs = self.update_inputs();
        inputs.compat = Some(issue);
        crate::updates::decide::decide(&inputs)?
            .popover
            .buttons
            .into_iter()
            .find(|b| b.primary)
    }

    /// Everything the update decision reads, from the live state.
    pub fn update_inputs(&self) -> Inputs {
        let updates = &self.updates;
        let host = updates.server_host.as_ref();
        let server_version = updates
            .server_status
            .as_ref()
            .map(|s| s.current_version.clone())
            .or_else(|| self.health.as_ref().and_then(|h| h.version.clone()));
        let server_label = match (host, self.active_server.as_ref()) {
            (Some(h), _) if h.platform.is_some() => h.platform.clone().unwrap_or_default(),
            (_, Some(active)) if active.kind == ServerKind::Local => "Local".to_owned(),
            (Some(h), _) => h.name.clone(),
            (None, Some(active)) => active.name.clone(),
            (None, None) => String::new(),
        };
        Inputs {
            app_version: app_version().to_owned(),
            latest: updates.latest.clone(),
            server_version,
            server_status: updates.server_status.clone(),
            placement: updates.placement_override.clone().or_else(|| {
                placement_for(
                    self.server_is_app_bound(),
                    updates.server_status.as_ref(),
                    host,
                )
            }),
            server_label,
            compat: self.compat_issue(),
            working_bots: self
                .agents
                .iter()
                .filter(|a| {
                    matches!(
                        a.mood,
                        AgentMood::Focused | AgentMood::Researching | AgentMood::Collaborating
                    )
                })
                .count(),
            app: updates.app.clone(),
            server_installing: updates.server_busy && !updates.checking,
        }
    }

    /// What the footer shows now: an actionable state, or (after Check for Updates…) a quiet one.
    pub fn update_view(&self) -> Option<UpdateView> {
        present(
            &self.update_inputs(),
            self.updates.open,
            self.updates.checking,
        )
    }

    pub fn set_updates_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.updates.open != open {
            self.updates.open = open;
            cx.notify();
        }
    }

    /// At launch: look up everything now and again every hour.
    pub fn start_updates(&mut self, cx: &mut Context<Self>) {
        if self.updates.loop_started {
            return;
        }
        self.updates.loop_started = true;
        self.refresh_updates(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_EVERY).await;
                if this
                    .update(cx, |state, cx| state.refresh_updates(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// Reads the server's update status and host, and looks up the latest releases.
    pub fn refresh_updates(&mut self, cx: &mut Context<Self>) {
        self.fetch_updates(false, cx);
    }

    /// Asks the server to check now as well as looking up the releases; with `open_popover`
    /// (RushDino › Check for Updates…) the footer popover shows the answer.
    pub fn check_for_updates(&mut self, open_popover: bool, cx: &mut Context<Self>) {
        if open_popover {
            self.updates.open = true;
        }
        self.fetch_updates(true, cx);
    }

    fn fetch_updates(&mut self, ask_server: bool, cx: &mut Context<Self>) {
        if ask_server {
            if self.updates.checking {
                return;
            }
            self.updates.checking = true;
            self.updates.feedback = None;
            cx.notify();
        }
        let api = self.api.clone();
        let fetch = self.updates.fetcher.clone();
        let generation = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move {
                let (status, host) = match api {
                    Some(api) if ask_server => {
                        let (status, host) =
                            tokio::join!(api.post_version_check(), api.get_server_host());
                        (Some(status), host.ok())
                    }
                    Some(api) => {
                        let (status, host) =
                            tokio::join!(api.get_version_status(), api.get_server_host());
                        (Some(status), host.ok())
                    }
                    None => (None, None),
                };
                (status, host, fetch().await)
            },
            move |state, (status, host, latest), cx| {
                if ask_server {
                    state.updates.checking = false;
                }
                if state.connection_generation == generation {
                    match status {
                        Some(Ok(status)) => {
                            if ask_server {
                                state.note_update_feedback(
                                    match status.staged.as_ref() {
                                        Some(staged) => {
                                            format!("Update v{} staged and ready.", staged.version)
                                        }
                                        None => "No newer stable release is available.".to_owned(),
                                    },
                                    false,
                                    cx,
                                );
                            }
                            state.updates.server_status = Some(status);
                        }
                        Some(Err(err)) if ask_server => {
                            state.note_update_feedback(err.message, true, cx);
                        }
                        _ => {}
                    }
                    if host.is_some() {
                        state.updates.server_host = host;
                    }
                }
                match latest {
                    Ok(latest) => state.updates.latest = latest,
                    Err(err) => log::debug!("release lookup failed: {err}"),
                }
            },
        );
    }

    /// Shows a note under Settings › Server's version row; a success note fades after a while.
    fn note_update_feedback(&mut self, message: String, is_error: bool, cx: &mut Context<Self>) {
        self.updates.feedback = Some((message.clone(), is_error));
        if is_error {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(crate::theme::NOTE_HIDE_AFTER)
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.updates.feedback.as_ref() == Some(&(message, false)) {
                    state.updates.feedback = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Runs a server request; `done` gets the new status and the follow-up note.
    fn server_update_request<F, Fut>(&mut self, cx: &mut Context<Self>, call: F, note: &'static str)
    where
        F: FnOnce(std::sync::Arc<crate::client::ApiClient>) -> Fut,
        Fut: std::future::Future<
                Output = Result<
                    Option<crate::models::UpdateStatusSnapshot>,
                    crate::client::ApiError,
                >,
            > + Send
            + 'static,
    {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.updates.server_busy {
            return;
        }
        self.updates.server_busy = true;
        self.updates.feedback = None;
        let generation = self.connection_generation;
        self.spawn_tokio(cx, call(api), move |state, result, cx| {
            state.updates.server_busy = false;
            if state.connection_generation != generation {
                return;
            }
            match result {
                Ok(Some(status)) => {
                    state.updates.server_status = Some(status);
                    state.note_update_feedback(note.to_owned(), false, cx);
                }
                Ok(None) => {
                    if let Some(status) = state.updates.server_status.as_mut() {
                        status.apply_requested = true;
                    }
                    state.note_update_feedback(note.to_owned(), false, cx);
                }
                Err(err) => state.note_update_feedback(err.message, true, cx),
            }
        });
        cx.notify();
    }

    /// Installs the staged server update: the managed launcher restarts the server on the new
    /// version and the app reconnects on its own. With `then_app` the desktop update follows
    /// once the server accepted (server first, then the app).
    pub fn install_server_update(&mut self, then_app: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.updates.server_busy {
            return;
        }
        self.updates.server_busy = true;
        self.updates.feedback = None;
        let generation = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move {
                api.post_version_upgrade().await?;
                // The server may already be restarting; the request stands either way.
                Ok::<_, crate::client::ApiError>(api.get_version_status().await.ok())
            },
            move |state, result, cx| {
                state.updates.server_busy = false;
                if state.connection_generation != generation {
                    return;
                }
                match result {
                    Ok(status) => {
                        match status {
                            Some(status) => state.updates.server_status = Some(status),
                            None => {
                                if let Some(status) = state.updates.server_status.as_mut() {
                                    status.apply_requested = true;
                                }
                            }
                        }
                        state.note_update_feedback(
                            "Installing. The server restarts and RushDino reconnects on its own."
                                .to_owned(),
                            false,
                            cx,
                        );
                        if then_app {
                            state.update_app(cx);
                        }
                    }
                    Err(err) => state.note_update_feedback(err.message, true, cx),
                }
            },
        );
        cx.notify();
    }

    pub fn retry_server_update(&mut self, cx: &mut Context<Self>) {
        self.server_update_request(
            cx,
            |api| async move { api.post_version_retry().await.map(Some) },
            "Retry queued for the managed launcher.",
        );
    }

    pub fn set_server_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
        self.server_update_request(
            cx,
            move |api| async move { api.patch_version_mode(mode).await.map(Some) },
            "Update setting saved.",
        );
    }

    /// The desktop's own update: download and verify the disk image and open it (macOS), or
    /// open the release page. Replacing the app in place is a later step.
    pub fn update_app(&mut self, cx: &mut Context<Self>) {
        if self.updates.app == AppPhase::Working {
            return;
        }
        let current = app_version();
        let version = self
            .updates
            .latest
            .desktop
            .as_ref()
            .filter(|v| semver::Version::parse(current).is_ok_and(|cur| **v > cur))
            .map(|v| v.to_string());
        let Some(version) = version else {
            cx.open_url(RELEASES_PAGE);
            return;
        };
        self.updates.app = AppPhase::Working;
        self.spawn_tokio(
            cx,
            async move {
                app_action::run(
                    &version,
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                    &app_action::default_work_dir(),
                    &HttpsTransport,
                    &app_action::system_opener(),
                )
                .await
            },
            |state, result, cx| match result {
                Ok(Outcome::ImageOpened(_)) => state.updates.app = AppPhase::Handed,
                Ok(Outcome::OpenReleasePage(url)) => {
                    cx.open_url(&url);
                    state.updates.app = AppPhase::Idle;
                }
                Err(message) => state.updates.app = AppPhase::Failed(message),
            },
        );
        cx.notify();
    }

    /// A popover or error-page button.
    pub fn run_update_action(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Later => self.set_updates_open(false, cx),
            Action::UpdateApp => self.update_app(cx),
            Action::InstallServer => self.install_server_update(false, cx),
            Action::RetryServer => self.retry_server_update(cx),
            Action::UpdateBoth => self.install_server_update(true, cx),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.set_updates_open(false, cx);
            }
        }
    }
}
