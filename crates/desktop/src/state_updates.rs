//! Updates as the app sees them: fetching the server's update status and the latest releases
//! (at launch, after each connect, hourly), the server actions both Settings › Server and the
//! footer popover use, and the desktop's own update (check, verified download, confirmation,
//! in-place install) that the footer and Settings › App both drive. The decisions are
//! [`crate::updates::decide`]; the drawing is `shell::updates`.

use gpui::{ClipboardItem, Context};

use super::{AppState, ServerStatus};
use crate::client::backend::CompatIssue;
use crate::models::UpdateMode;
use crate::models::agents::AgentMood;
use crate::updates::decide::{
    Action, Inputs, ServerPlacement, UpdateView, placement_for, present, server_offer,
};
use crate::updates::{AppPhase, REFRESH_EVERY, app_version};

/// Wait for the host to serve a different deployment, tolerating the restart outage.
async fn wait_for_hosted_deployment(
    api: &crate::client::ApiClient,
    old_id: &str,
) -> Result<crate::models::UpdateStatusSnapshot, String> {
    tokio::time::timeout(std::time::Duration::from_secs(120), async {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if let Ok(status) = api.get_version_status().await
                && status.hosted_update.as_ref().is_some_and(|h| h.deployment_id != old_id)
            {
                return status;
            }
        }
    })
    .await
    .map_err(|_| "Update was requested, but the new deployment did not respond in time. Check the server before retrying.".to_owned())
}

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

    /// The connected server offers less than this app reads (its API level is lower), so its
    /// data would be missing.
    pub fn server_behind_app(&self) -> bool {
        match &self.server_status {
            ServerStatus::Ready(health) => crate::client::backend::server_behind_app(health),
            _ => false,
        }
    }

    /// The app holds the server's data back: the server is behind, and this run was not told
    /// to show it anyway.
    pub fn server_gated(&self) -> bool {
        self.server_behind_app()
            && (self.server_gate_waived.is_none()
                || self.server_gate_waived != self.server_identity())
    }

    /// "Connect anyway" (development builds): show this server's data although it is behind.
    pub fn waive_server_gate(&mut self, cx: &mut Context<Self>) {
        self.server_gate_waived = self.server_identity();
        cx.notify();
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
        Inputs {
            app_version: app_version().to_owned(),
            app_latest: updates.desktop_version(),
            server_latest: updates.latest_server.clone(),
            server_version,
            server_status: updates.server_status.clone(),
            placement: updates.placement_override.clone().or_else(|| {
                placement_for(
                    self.server_is_app_bound(),
                    updates.server_status.as_ref(),
                    host,
                )
            }),
            compat: self.compat_issue(),
            server_behind: self.server_behind_app(),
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
            server_error: updates
                .feedback
                .as_ref()
                .filter(|(_, is_error)| *is_error)
                .map(|(message, _)| message.clone()),
        }
    }

    /// What the footer shows now: an actionable state, or (after Check for Updates…) a quiet one.
    pub fn update_view(&self) -> Option<UpdateView> {
        present(
            &self.update_inputs(),
            self.updates.open,
            self.updates.checking || self.updates.desktop_checking,
        )
    }

    pub fn set_updates_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.updates.open != open {
            self.updates.open = open;
            if open
                && let Some(api) = self.api.clone()
                && self.begin_popover_status_check()
            {
                let generation = self.connection_generation;
                self.spawn_tokio(
                    cx,
                    async move { api.get_version_status().await },
                    move |state, result, cx| {
                        state.updates.checking = false;
                        if state.connection_generation != generation {
                            return;
                        }
                        match result {
                            Ok(status) => state.updates.server_status = Some(status),
                            Err(err) => state.note_update_feedback(err.message, true, cx),
                        }
                    },
                );
            }
            cx.notify();
        }
    }

    // The host can replace a deployment without Desktop reconnecting. Never offer a
    // restart based on the previous deployment while waiting or after a failed read.
    fn begin_popover_status_check(&mut self) -> bool {
        if self.updates.checking || self.updates.server_busy || self.server_is_app_bound() {
            return false;
        }
        self.updates.status_revision = self.updates.status_revision.wrapping_add(1);
        self.updates.server_status = None;
        self.updates.checking = true;
        true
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
        self.check_desktop_update(ask_server, cx);
        let api = self.api.clone();
        let fetch = self.updates.server_fetcher.clone();
        let revision = self.updates.status_revision;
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
                // First, so the note below knows the latest release.
                match latest {
                    Ok(latest) => state.updates.latest_server = latest,
                    Err(err) => log::debug!("release lookup failed: {err}"),
                }
                if state.connection_generation == generation {
                    if host.is_some() {
                        state.updates.server_host = host;
                    }
                    if state.updates.status_revision != revision {
                        return;
                    }
                    let mut checked = false;
                    match status {
                        Some(Ok(status)) => {
                            state.updates.server_status = Some(status);
                            checked = ask_server;
                        }
                        Some(Err(err)) if ask_server => {
                            state.note_update_feedback(err.message, true, cx);
                        }
                        _ => {}
                    }
                    if checked && let Some(note) = state.check_note() {
                        state.note_update_feedback(note, false, cx);
                    }
                }
            },
        );
    }

    /// The note after Check for updates: what the check found, unless the version row already
    /// says it (a newer version and how to install it).
    fn check_note(&self) -> Option<String> {
        let inputs = self.update_inputs();
        let hosted = inputs
            .server_status
            .as_ref()
            .is_some_and(|s| s.hosted_update.is_some());
        match server_offer(&inputs) {
            Some(offer) if inputs.placement == Some(ServerPlacement::Managed) => {
                Some(format!("Update v{} staged and ready.", offer.to))
            }
            Some(_) => None,
            None if hosted => Some("Server update status checked.".to_owned()),
            None => Some("No newer stable release is available.".to_owned()),
        }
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

    /// Asks the server's host to deploy the newest release and waits until the new server
    /// answers. With `then_app` the desktop update follows; a server that declined or did not
    /// come back leaves the app as it is.
    pub fn deploy_hosted_update(&mut self, then_app: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(hosted) = self
            .updates
            .server_status
            .as_ref()
            .and_then(|s| s.hosted_update.as_ref())
        else {
            return;
        };
        if self.updates.server_busy || hosted.pending {
            return;
        }
        let old_id = hosted.deployment_id.clone();
        let identity = self.server_identity();
        let revision = self.updates.server_scope_revision;
        self.updates.server_busy = true;
        self.updates.feedback = None;
        self.spawn_tokio(
            cx,
            async move {
                let response = api
                    .post_version_deploy(&old_id)
                    .await
                    .map_err(|e| e.message)?;
                if response.get("accepted").and_then(|v| v.as_bool()) != Some(true) {
                    return Err("The server did not accept the update request.".to_owned());
                }
                wait_for_hosted_deployment(&api, &old_id).await
            },
            move |state, result, cx| {
                if state.server_identity() != identity
                    || state.updates.server_scope_revision != revision
                {
                    return;
                }
                state.updates.server_busy = false;
                match result {
                    Ok(status) => {
                        state.updates.server_status = Some(status);
                        state.note_update_feedback(
                            "Server deployment changed and is responding.".to_owned(),
                            false,
                            cx,
                        );
                        if then_app {
                            state.update_app(cx);
                        }
                    }
                    Err(message) => {
                        // A previously pending snapshot is no longer reliable after a timeout.
                        state.updates.server_status = None;
                        state.note_update_feedback(message, true, cx);
                        state.refresh_updates(cx);
                    }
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

    /// Looks for a newer desktop release (the same answer the footer and Settings › App show).
    /// An `explicit` check (the operator asked) also clears an earlier failure or saved note.
    pub fn check_desktop_update(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if self.updates.desktop_checking {
            return;
        }
        self.updates.desktop_checking = true;
        if explicit {
            self.updates.desktop_check_error = None;
            if matches!(self.updates.app, AppPhase::Failed(_) | AppPhase::Saved(_)) {
                self.updates.app = AppPhase::Idle;
            }
        }
        let check = self.updates.desktop_checker.clone();
        self.spawn_tokio(cx, async move { check().await }, |state, result, _| {
            state.updates.desktop_checking = false;
            match result {
                Ok(release) => {
                    state.updates.desktop_checked = true;
                    state.updates.desktop_check_error = None;
                    state.updates.desktop_release = release;
                }
                Err(error) => {
                    log::debug!("desktop update check failed: {error}");
                    state.updates.desktop_check_error =
                        Some(format!("Could not check for desktop updates: {error}"));
                }
            }
        });
        cx.notify();
    }

    /// The desktop's own update: download and verify the release, ask to continue (it warns to
    /// save open edits), install it, and quit when the install replaced the app.
    pub fn update_app(&mut self, cx: &mut Context<Self>) {
        if self.updates.app == AppPhase::Working {
            return;
        }
        let Some(release) = self.updates.desktop_release.clone() else {
            self.updates.app = AppPhase::Failed(
                "No desktop update is available for this platform yet.".to_owned(),
            );
            cx.notify();
            return;
        };
        self.updates.app = AppPhase::Working;
        let version = release.version.clone();
        self.spawn_tokio(
            cx,
            async move { crate::desktop_updates::download(&release).await },
            move |state, result, cx| match result {
                Ok(path) => state.confirm_desktop_install(path, version, cx),
                Err(error) => {
                    state.updates.app =
                        AppPhase::Failed(format!("Could not download desktop update: {error:#}"));
                }
            },
        );
        cx.notify();
    }

    fn confirm_desktop_install(
        &mut self,
        path: tempfile::TempPath,
        version: String,
        cx: &mut Context<Self>,
    ) {
        crate::menu_bar::show_app_if_closed(cx);
        let Some(window) = cx
            .active_window()
            .or_else(|| cx.windows().into_iter().next())
            .map(|window| crate::theme::popover::behind(window, cx))
        else {
            self.updates.app =
                AppPhase::Failed("Could not open the restart confirmation. Try again.".to_owned());
            return;
        };
        let weak = cx.weak_entity();
        let confirmation = window.update(cx, |_, window, cx| {
            let answer = window.prompt(
                gpui::PromptLevel::Warning,
                "Continue with the desktop update?",
                Some(
                    "Save any open edits. RushDino will restart if it can install the update here.",
                ),
                &["Continue Update", "Cancel"],
                cx,
            );
            cx.spawn(async move |cx| {
                let confirmed = answer.await == Ok(0);
                let _ = weak.update(cx, |state, cx| {
                    if confirmed {
                        state.install_desktop_update(path, version, cx);
                    } else {
                        state.updates.app = AppPhase::Idle;
                        cx.notify();
                    }
                });
            })
            .detach();
        });
        if confirmation.is_err() {
            self.updates.app =
                AppPhase::Failed("Could not open the restart confirmation. Try again.".to_owned());
        }
    }

    fn install_desktop_update(
        &mut self,
        path: tempfile::TempPath,
        version: String,
        cx: &mut Context<Self>,
    ) {
        use crate::desktop_install::{InstallOutcome, install};
        self.spawn_tokio(
            cx,
            async move { tokio::task::spawn_blocking(move || install(path, &version)).await },
            |state, result, cx| match result {
                Ok(Ok(InstallOutcome::Restart)) => cx.quit(),
                Ok(Ok(InstallOutcome::Downloaded(path))) => {
                    state.updates.app = AppPhase::Saved(path.display().to_string());
                }
                Ok(Err(error)) => {
                    state.updates.app =
                        AppPhase::Failed(format!("Could not install desktop update: {error:#}"));
                }
                Err(error) => {
                    state.updates.app = AppPhase::Failed(format!("Desktop update failed: {error}"));
                }
            },
        );
    }

    /// A popover or error-page button.
    pub fn run_update_action(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Later => self.set_updates_open(false, cx),
            Action::UpdateApp => self.update_app(cx),
            Action::InstallServer => self.install_server_update(false, cx),
            Action::DeployServer => self.deploy_hosted_update(false, cx),
            Action::RetryServer => self.retry_server_update(cx),
            Action::UpdateBoth => self.install_server_update(true, cx),
            Action::DeployBoth => self.deploy_hosted_update(true, cx),
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                self.set_updates_open(false, cx);
                self.note_update_feedback(format!("Copied {text}"), false, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_updates::DesktopRelease;
    use crate::updates::decide::Part;

    #[test]
    fn updates_popover_rechecks_a_hosted_server_before_offering_update_both() {
        let mut state = AppState::new_idle();
        let updates = &mut state.updates;
        updates.open = true;
        updates.placement_override = Some(ServerPlacement::Hosted { image: true });
        updates.desktop_release = Some(DesktopRelease::fixture("99.0.0"));
        updates.latest_server = Some(semver::Version::new(0, 2, 0));
        let snapshot = |version: &str| {
            serde_json::from_value(serde_json::json!({
                "currentVersion": version, "installSupported": false, "managedService": false,
                "effectiveMode": "off", "hostedUpdate": {"deploymentId": version, "pending": false}
            }))
            .unwrap()
        };
        updates.server_status = Some(snapshot("0.1.10"));
        assert_eq!(state.update_view().unwrap().popover.rows.len(), 2);
        assert!(state.begin_popover_status_check());
        assert!(!state.begin_popover_status_check());
        assert!(state.updates.server_status.is_none());
        assert_eq!(state.update_view().unwrap().popover.rows.len(), 1);
        state.updates.checking = false;
        state.updates.server_status = Some(snapshot("0.2.0"));
        let view = state.update_view().unwrap();
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].part, Part::App);
    }
}
