//! Updates as the app sees them: fetching the server's update status and the latest releases
//! (at launch, after each connect, hourly), the server actions both Settings › Server and the
//! footer popover use, and the desktop's own update (check, verified download, confirmation,
//! in-place install) that the footer and Settings › App both drive. The decisions are
//! [`crate::runtime::updates::decide`]; the drawing is `shell::updates`.

use gpui::{ClipboardItem, Context};

use super::{AppState, ServerStatus};
use crate::client::backend::CompatIssue;
use crate::models::UpdateMode;
use crate::models::agents::AgentMood;
use crate::runtime::updates::decide::{
    Action, Inputs, ServerPlacement, UpdateView, placement_for, present, server_offer,
};
use crate::runtime::updates::{AppPhase, Compatibility, REFRESH_EVERY, ServerWork, app_version};

enum ServerAction {
    Download,
    Retry,
    Mode(UpdateMode),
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
        let host = updates.server_host.as_ref();
        let server_version = updates
            .server_status
            .as_ref()
            .map(|s| s.current_version.clone())
            .or_else(|| self.health.as_ref().and_then(|h| h.version.clone()));
        Inputs {
            running: match &self.server_status {
                ServerStatus::Ready(h) => Compatibility::running(h),
                _ => None,
            },
            target_app: updates
                .desktop_release
                .as_ref()
                .and_then(|r| r.compatibility),
            target_server: updates.server_compatibility,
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
            server_check_error: updates.server_check_error.clone(),
            server_work: updates.work,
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
        self.check_server_update(cx);
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        self.updates.open = true;
        self.check_desktop_update(false, cx);
        self.check_server_update(cx);
        cx.notify();
    }

    /// Reading status must never stage a binary. Download Update is the only
    /// explicit path to POST /version/check.
    pub fn check_server_update(&mut self, cx: &mut Context<Self>) {
        if self.server_is_app_bound() {
            self.check_desktop_update(false, cx);
            return;
        }
        let Some(revision) = self.updates.begin(ServerWork::Checking) else {
            return;
        };
        let api = self.api.clone();
        let fetch = self.updates.server_fetcher.clone();

        self.updates.server_check_error = None;
        self.spawn_tokio(
            cx,
            async move {
                let read = async {
                    let api = api?;
                    let (status, host, health) = tokio::join!(
                        api.get_version_status(),
                        api.get_server_host(),
                        api.health()
                    );
                    Some((status, host.ok(), health.ok()))
                };
                tokio::join!(read, fetch())
            },
            move |state, (response, latest), _| {
                if !state.updates.finish(revision) {
                    return;
                }
                let u = &mut state.updates;
                let latest = latest.ok().flatten();
                u.server_compatibility = latest.as_ref().and_then(|r| r.compatibility);
                u.latest_server = latest.map(|r| r.version);
                match response {
                    Some((Ok(status), host, health)) => {
                        u.server_host = host;
                        u.server_status = Some(status);
                        if let Some(health) = health
                            && matches!(state.server_status, ServerStatus::Ready(_))
                        {
                            state.health = Some(health.clone());
                            state.server_status = ServerStatus::Ready(health);
                        }
                    }
                    Some((Err(err), _, _)) => {
                        u.server_status = None;
                        u.server_check_error =
                            Some(if matches!(err.status_code, Some(401 | 403)) {
                                "Ask the server administrator to check for a compatible release."
                                    .into()
                            } else {
                                format!("Could not check the server. {}", err.message)
                            });
                    }
                    None => {
                        u.server_status = None;
                        u.server_check_error =
                            Some("Connect to a server to check its version.".into());
                    }
                }
            },
        );
        cx.notify();
    }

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

    fn server_action(&mut self, action: ServerAction, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let inputs = self.update_inputs();
        if inputs.placement != Some(ServerPlacement::Managed) || inputs.server_pending() {
            return;
        }
        if inputs.server_status.is_none() || inputs.app == AppPhase::Working {
            return;
        }
        let (work, note) = match action {
            ServerAction::Download if inputs.offers(&Action::DownloadServer) => {
                (ServerWork::Downloading, "Server download checked.")
            }
            ServerAction::Retry
                if inputs
                    .recovery()
                    .is_some_and(|b| b.action == Action::RetryServer) =>
            {
                (
                    ServerWork::Retrying,
                    "Retry queued for the managed launcher.",
                )
            }
            ServerAction::Mode(_) => (ServerWork::SavingMode, "Update setting saved."),
            _ => return,
        };
        let Some(revision) = self.updates.begin(work) else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move {
                match action {
                    ServerAction::Download => api.post_version_check().await,
                    ServerAction::Retry => api.post_version_retry().await,
                    ServerAction::Mode(mode) => api.patch_version_mode(mode).await,
                }
            },
            move |state, result, cx| {
                if !state.updates.finish(revision) {
                    return;
                }
                match result {
                    Ok(status) => {
                        let missing = work == ServerWork::Downloading
                            && !status.staged.as_ref().is_some_and(|staged| {
                                crate::runtime::updates::decide::newer(
                                    &staged.version,
                                    &status.current_version,
                                )
                            });
                        state.updates.server_status = Some(status);
                        if missing {
                            state.note_update_feedback(
                                "The server did not stage a newer release. Check again.".into(),
                                true,
                                cx,
                            );
                        } else {
                            state.note_update_feedback(note.into(), false, cx);
                        }
                    }
                    Err(err) => state.note_update_feedback(err.message, true, cx),
                }
            },
        );
        cx.notify();
    }

    /// Bind both the request and the follow-up to the versions the operator saw.
    fn install_server(&mut self, action: Action, then_app: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let inputs = self.update_inputs();
        let Some(offer) = server_offer(&inputs) else {
            return;
        };
        if !offer.action.as_ref().is_some_and(|b| b.action == action)
            || inputs.app == AppPhase::Working
            || (then_app && !inputs.can_pair())
        {
            return;
        }
        let old_id = inputs
            .server_status
            .as_ref()
            .and_then(|s| s.hosted_update.as_ref())
            .map(|h| h.deployment_id.clone());
        let Some(revision) = self.updates.begin(ServerWork::Installing) else {
            return;
        };
        let identity = self.server_identity();
        let app = then_app
            .then(|| self.updates.desktop_release.clone())
            .flatten();
        self.spawn_tokio(
            cx,
            async move {
                crate::runtime::updates::verify::install(&api, &offer.to, old_id.as_deref()).await
            },
            move |state, result, cx| {
                if !state.updates.finish(revision) || state.server_identity() != identity {
                    return;
                }
                match result {
                    Ok((status, health)) => {
                        state.updates.server_status = Some(status);
                        if matches!(state.server_status, ServerStatus::Ready(_)) {
                            state.health = Some(health.clone());
                            state.server_status = ServerStatus::Ready(health);
                        }
                        state.note_update_feedback("Server updated.".into(), false, cx);
                        if let Some(release) = app {
                            state.download_desktop(release, cx);
                        }
                    }
                    Err(message) => {
                        state.updates.server_status = None;
                        state.note_update_feedback(message, true, cx);
                    }
                }
            },
        );
        cx.notify();
    }

    pub fn deploy_hosted_update(&mut self, then_app: bool, cx: &mut Context<Self>) {
        self.install_server(Action::DeployServer, then_app, cx);
    }

    pub fn set_server_update_mode(&mut self, mode: UpdateMode, cx: &mut Context<Self>) {
        self.server_action(ServerAction::Mode(mode), cx);
    }

    /// Looks for a newer desktop release (the same answer the footer and Settings › App show).
    /// An `explicit` check (the operator asked) also clears an earlier failure or saved note.
    pub fn check_desktop_update(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if self.updates.desktop_checking
            || self.updates.app == AppPhase::Working
            || self.updates.work == ServerWork::Installing
        {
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
        if self.update_inputs().server_pending() || self.updates.app == AppPhase::Working {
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
        if inputs.server_pending() || !self.server_status.is_ready() || inputs.app_latest.is_none()
        {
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
            || self.update_inputs().server_pending()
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
            Action::Check if self.server_gated() => self.check_server_update(cx),
            Action::Check => self.check_for_updates(cx),
            Action::DownloadServer => self.server_action(ServerAction::Download, cx),
            Action::InstallServer => self.install_server(Action::InstallServer, false, cx),
            Action::DeployServer => self.deploy_hosted_update(false, cx),
            Action::RetryServer => self.server_action(ServerAction::Retry, cx),
            Action::UpdateBoth => self.install_server(Action::InstallServer, true, cx),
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
    use crate::runtime::updates::apply::DesktopRelease;
    use crate::runtime::updates::decide::Part;

    #[test]
    fn updates_popover_rechecks_a_hosted_server_before_offering_update_both() {
        let mut state = AppState::new_idle();
        state.server_status=ServerStatus::Ready(serde_json::from_value(serde_json::json!({"status":"ok","api_version":3,"min_client_api_version":1,"api_level":Compatibility::desktop().api_level})).unwrap());
        let updates = &mut state.updates;
        updates.server_compatibility = Some(Compatibility::desktop());
        updates.open = true;
        updates.placement_override = Some(ServerPlacement::Hosted { image: true });
        updates.desktop_release = Some(DesktopRelease::fixture("99.0.0"));
        updates.desktop_release.as_mut().unwrap().compatibility = Some(Compatibility::desktop());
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
        let revision = state.updates.begin(ServerWork::Checking).unwrap();
        assert!(state.updates.begin(ServerWork::Checking).is_none());
        assert_eq!(state.update_view().unwrap().popover.rows.len(), 1);
        assert!(state.updates.finish(revision));
        state.updates.server_status = Some(snapshot("0.2.0"));
        let view = state.update_view().unwrap();
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].part, Part::App);
    }
}

#[cfg(test)]
mod update_checks {
    use super::*;
    use crate::runtime::updates::decide::FooterState;
    fn sample() -> AppState {
        let mut s = AppState::new_idle();
        s.updates.server_compatibility = Some(Compatibility::desktop());
        s.updates.open = true;
        s.updates.desktop_checked = true;
        s.updates.server_status = Some(
            serde_json::from_value(serde_json::json!({
                "currentVersion":"0.1.10","installSupported":false,"managedService":false,
                "effectiveMode":"off","hostedUpdate":{"deploymentId":"old","pending":false}
            }))
            .unwrap(),
        );

        s.updates.latest_server = Some(semver::Version::new(0, 1, 10));
        s
    }
    #[test]
    fn app_error_offers_a_fresh_check() {
        let mut s = sample();
        s.updates.desktop_check_error = Some("offline".into());
        assert_ne!(s.update_view().unwrap().footer, FooterState::UpToDate);
    }
    #[test]
    fn server_check_error_prevents_up_to_date_footer() {
        let mut s = sample();
        s.updates.server_check_error = Some("timeout".into());
        assert_ne!(s.update_view().unwrap().footer, FooterState::UpToDate);
    }
    #[test]
    fn missing_feed_is_not_up_to_date() {
        let mut s = sample();
        s.updates.latest_server = None;
        assert_ne!(s.update_view().unwrap().footer, FooterState::UpToDate);
    }
    #[test]
    fn failed_check_disables_a_stale_deploy() {
        let mut s = sample();
        s.updates.latest_server = Some(semver::Version::new(0, 2, 0));
        s.updates.feedback = Some(("timeout".into(), true));
        assert!(
            !s.update_view()
                .unwrap()
                .popover
                .buttons
                .iter()
                .any(|b| b.action == Action::DeployServer)
        );
    }
    #[test]
    fn checking_or_changing_mode_cannot_offer_a_cached_install() {
        for work in [
            ServerWork::Checking,
            ServerWork::SavingMode,
            ServerWork::Retrying,
            ServerWork::Downloading,
        ] {
            let mut state = sample();
            state.updates.latest_server = Some(semver::Version::new(0, 2, 0));
            state.updates.begin(work).unwrap();
            let view = state.update_view().unwrap();
            assert_eq!(view.footer, FooterState::Checking);
            assert_eq!(view.popover.title, work.label());
            assert!(!state.update_inputs().offers(&Action::DeployServer));
        }
    }

    #[test]
    fn hosted_integration_survives_missing_host_info_and_app_check_failure() {
        let mut state = sample();
        state.updates.desktop_check_error = Some("offline".into());
        state.updates.latest_server = Some(semver::Version::new(0, 2, 0));
        assert!(state.update_inputs().offers(&Action::DeployServer));
        let view = state.update_view().unwrap();
        assert_eq!(
            view.popover.buttons.last().unwrap().action,
            Action::DeployServer
        );
        assert!(view.popover.note.unwrap().contains("offline"));
    }

    #[test]
    fn managed_unstaged_server_offers_download_update() {
        let mut s = sample();
        s.updates.latest_server = Some(semver::Version::new(0, 2, 0));
        let status = s.updates.server_status.as_mut().unwrap();
        status.hosted_update = None;
        status.managed_service = true;
        status.install_supported = true;
        assert!(s.update_inputs().offers(&Action::DownloadServer));
        assert_ne!(s.update_view().unwrap().footer, FooterState::UpToDate);
    }
}

#[cfg(test)]
mod update_gate {
    use super::*;
    #[test]
    fn hosted_server_already_at_latest_does_not_offer_deploy_when_behind() {
        let mut s = AppState::new_idle();
        s.updates.server_status = Some(
            serde_json::from_value(serde_json::json!({
                "currentVersion":"0.2.0","installSupported":false,"managedService":false,
                "effectiveMode":"off","hostedUpdate":{"deploymentId":"old","pending":false}
            }))
            .unwrap(),
        );

        s.updates.latest_server = Some(semver::Version::new(0, 2, 0));
        let mut i = s.update_inputs();
        i.server_behind = true;
        assert!(server_offer(&i).is_none());
        let v = crate::runtime::updates::decide::decide(&i).unwrap();
        assert!(
            !v.popover
                .buttons
                .iter()
                .any(|b| b.action == Action::DeployServer),
            "{:?}",
            v.popover.buttons
        );
    }
    #[test]
    fn missing_release_cannot_install_from_connection_error() {
        let s = AppState::new_idle();
        assert!(s.compat_button(CompatIssue::ServerNeedsNewerApp).is_none());
    }
}
