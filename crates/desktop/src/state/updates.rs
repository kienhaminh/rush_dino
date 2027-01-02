//! Desktop self-update lifecycle driven by `AppState` (check, verified download, confirmation,
//! in-place install) plus live server API compatibility checks from `/healthz`.

use gpui::Context;

use super::{AppState, ServerStatus};
use crate::client::backend::CompatIssue;
use crate::models::agents::AgentMood;
use crate::runtime::updates::decide::{Action, Inputs, UpdateView, present};
use crate::runtime::updates::{AppPhase, Compatibility, REFRESH_EVERY, app_version};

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
    pub fn compat_button(
        &self,
        issue: CompatIssue,
    ) -> Option<crate::runtime::updates::decide::ButtonSpec> {
        let mut inputs = self.update_inputs();
        inputs.compat = Some(issue);
        crate::runtime::updates::decide::decide(&inputs)?
            .popover
            .buttons
            .into_iter()
            .find(|b| b.primary)
    }

    /// Everything the update decision reads, from the live state.
    pub fn update_inputs(&self) -> Inputs {
        let updates = &self.updates;
        Inputs {
            running: match &self.server_status {
                ServerStatus::Ready(h) => Compatibility::running(h),
                _ => None,
            },
            target_app: updates
                .desktop_release
                .as_ref()
                .and_then(|r| r.compatibility),
            app_version: app_version().to_owned(),
            app_latest: (!updates.desktop_checking && updates.desktop_check_error.is_none())
                .then(|| updates.desktop_version())
                .flatten(),
            app_error: updates.desktop_check_error.clone().or_else(|| {
                (!updates.desktop_checked
                    && updates.desktop_release.is_none()
                    && !updates.desktop_checking)
                    .then(|| "Desktop has not been checked.".into())
            }),
            server_version: self.health.as_ref().and_then(|h| h.version.clone()),
            app_bound: self.server_is_app_bound(),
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
        }
    }

    /// What the footer shows now: an actionable state, or (after Check for Updates…) a quiet one.
    pub fn update_view(&self) -> Option<UpdateView> {
        present(
            &self.update_inputs(),
            self.updates.open,
            self.updates.desktop_checking,
        )
    }

    pub fn set_updates_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.updates.open != open {
            self.updates.open = open;
            if open {
                self.check_for_updates(cx);
            }
            cx.notify();
        }
    }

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

    pub fn refresh_updates(&mut self, cx: &mut Context<Self>) {
        self.check_desktop_update(false, cx);
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        self.updates.open = true;
        self.check_desktop_update(true, cx);
        cx.notify();
    }

    /// Looks for a newer desktop release (the same answer the footer and Settings › App show).
    /// An `explicit` check (the operator asked) also clears an earlier failure or saved note.
    pub fn check_desktop_update(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if self.updates.desktop_checking || self.updates.app == AppPhase::Working {
            return;
        }
        self.updates.desktop_checking = true;
        self.updates.desktop_check_error = None;
        if explicit && matches!(self.updates.app, AppPhase::Failed(_) | AppPhase::Saved(_)) {
            self.updates.app = AppPhase::Idle;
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
                    state.updates.desktop_release = None;
                    state.updates.desktop_checked = false;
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
        if self.update_inputs().app_latest.is_none() {
            self.check_desktop_update(true, cx);
            return;
        }
        if let Some(release) = self.updates.desktop_release.clone() {
            self.download_desktop(release, cx);
        }
    }

    fn download_desktop(
        &mut self,
        release: crate::runtime::updates::apply::DesktopRelease,
        cx: &mut Context<Self>,
    ) {
        if self.updates.desktop_release.as_ref() != Some(&release) {
            self.updates.app = AppPhase::Failed("The release changed. Check again.".into());
            return;
        }
        self.preflight_desktop(release, None, cx);
    }

    fn preflight_desktop(
        &mut self,
        release: crate::runtime::updates::apply::DesktopRelease,
        path: Option<tempfile::TempPath>,
        cx: &mut Context<Self>,
    ) {
        let inputs = self.update_inputs();
        let (Some(api), Some(target)) = (self.api.clone(), release.compatibility) else {
            self.updates.app =
                AppPhase::Failed("Could not verify desktop compatibility. Check again.".into());
            return;
        };
        let generation = self.connection_generation;
        let bundled = self.server_is_app_bound();
        if !self.server_status.is_ready() || inputs.app_latest.is_none() {
            self.updates.app =
                AppPhase::Failed("Check the connected server and release again.".into());
            return;
        }
        self.updates.app = AppPhase::Working;
        self.spawn_tokio(
            cx,
            async move { crate::runtime::updates::verify::desktop(&api, target, bundled).await },
            move |state, result, cx| {
                if !state.desktop_target_current(generation, &release) {
                    return;
                }
                if let Err(e) = result {
                    state.updates.app = AppPhase::Failed(e);
                    return;
                }
                if let Some(path) = path {
                    state.install_desktop_update(path, release.version, cx);
                } else {
                    state.fetch_desktop(release, generation, cx);
                }
            },
        );
        cx.notify();
    }

    fn desktop_target_current(
        &mut self,
        generation: u64,
        release: &crate::runtime::updates::apply::DesktopRelease,
    ) -> bool {
        if generation != self.connection_generation
            || !self.server_status.is_ready()
            || self.updates.desktop_release.as_ref() != Some(release)
        {
            self.updates.app =
                AppPhase::Failed("The server or release changed. Check again.".into());
            return false;
        }
        true
    }

    fn fetch_desktop(
        &mut self,
        release: crate::runtime::updates::apply::DesktopRelease,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let download = release.clone();
        self.spawn_tokio(
            cx,
            async move { crate::runtime::updates::apply::download(&download).await },
            move |state, result, cx| match result {
                Ok(path) => {
                    if state.desktop_target_current(generation, &release) {
                        state.confirm_desktop_install(path, release, generation, cx)
                    }
                }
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
        release: crate::runtime::updates::apply::DesktopRelease,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        crate::shell::tray::show_app_if_closed(cx);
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
                        if state.desktop_target_current(generation, &release) {
                            state.preflight_desktop(release, Some(path), cx);
                        }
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
        use crate::runtime::updates::install::{InstallOutcome, install};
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
            Action::Check => self.check_for_updates(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::updates::apply::DesktopRelease;
    use crate::runtime::updates::decide::{FooterState, Part};

    #[test]
    fn desktop_check_error_prevents_up_to_date_and_ready_release_offers_update() {
        let mut state = AppState::new_idle();
        state.updates.open = true;
        state.updates.desktop_checked = true;
        assert_eq!(state.update_view().unwrap().footer, FooterState::UpToDate);

        state.updates.desktop_check_error = Some("offline".into());
        assert_eq!(state.update_view().unwrap().footer, FooterState::Failed);

        state.updates.desktop_check_error = None;
        state.server_status = ServerStatus::Ready(
            serde_json::from_value(serde_json::json!({
                "status": "ok",
                "api_version": 3,
                "min_client_api_version": 1,
                "api_level": Compatibility::desktop().api_level
            }))
            .unwrap(),
        );
        let mut rel = DesktopRelease::fixture("99.0.0");
        rel.compatibility = Some(Compatibility::desktop());
        state.updates.desktop_release = Some(rel);
        let view = state.update_view().unwrap();
        assert_eq!(view.footer, FooterState::Ready);
        assert_eq!(view.popover.rows[0].part, Part::App);
    }
}
