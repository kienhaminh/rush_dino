//! Which footer state and which popover rows to show: pure functions of what is known, so every
//! case of the design (and "nothing to show") is a unit test.

use semver::Version;

use super::{AppPhase, ServerWork};
use crate::client::backend::CompatIssue;
use crate::models::UpdateStatusSnapshot;
use crate::models::chat::ServerHost;

/// The part of the system a row is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    App,
    Server,
}

/// How this app reaches the server, which decides how the server can update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerPlacement {
    /// This app started the server from its own bundle: one version, one update.
    AppBound,
    /// A managed service that can install an update itself (`post_version_upgrade`).
    Managed,
    /// A server that cannot install itself: a container that runs the new release once its host
    /// deploys it (`image`: Railway, Docker; nothing to press here), or `rushdino upgrade` on a
    /// host that is not managed.
    Hosted { image: bool },
    /// A program no release can replace: built from source, or installed outside the release
    /// locations. It updates where it was built or installed, never from this app.
    Source,
}

/// The placement from what the server and the connection say; `None` while the server's
/// update status is unknown (nothing can be said about how it updates).
pub fn placement_for(
    app_bound: bool,
    status: Option<&UpdateStatusSnapshot>,
    host: Option<&ServerHost>,
) -> Option<ServerPlacement> {
    if app_bound {
        return Some(ServerPlacement::AppBound);
    }
    let status = status?;
    if status.managed_service && status.install_supported {
        return Some(ServerPlacement::Managed);
    }
    let image = status.hosted_update.is_some()
        || host
            .and_then(|h| h.platform.as_deref())
            .is_some_and(|p| p.eq_ignore_ascii_case("railway") || p.eq_ignore_ascii_case("docker"));
    if !image && !status.install_supported {
        return Some(ServerPlacement::Source);
    }
    Some(ServerPlacement::Hosted { image })
}

/// The command for a host that updates by hand (`rushdino upgrade` in the CLI).
pub const UPDATE_COMMAND: &str = "rushdino upgrade";
/// How a server this app can't update gets a new version.
pub const SOURCE_HINT: &str = "Built from source or installed by hand, so it can't update itself. Rebuild or reinstall it on its host.";
/// The command that repairs an interrupted install on the host.
pub const REPAIR_COMMAND: &str = "rushdino updates repair";

/// Everything the decision reads.
#[derive(Debug, Clone)]
pub struct Inputs {
    pub running: Option<super::Compatibility>,
    pub target_app: Option<super::Compatibility>,
    pub target_server: Option<super::Compatibility>,
    pub app_version: String,
    pub app_error: Option<String>,
    pub server_check_error: Option<String>,
    pub server_work: ServerWork,
    pub app_latest: Option<Version>,
    /// The newest stable server release, when known.
    pub server_latest: Option<Version>,
    /// The connected server's version (its update status, else its health).
    pub server_version: Option<String>,
    pub server_status: Option<UpdateStatusSnapshot>,
    pub placement: Option<ServerPlacement>,
    /// The connection failed because the app and server cannot talk.
    pub compat: Option<CompatIssue>,
    /// The server offers a lower API level than this app reads, so its data would be missing.
    pub server_behind: bool,
    /// Bots at work now, for the note about the restart.
    pub working_bots: usize,
    pub app: AppPhase,
    /// Why the last server request did not go through (a busy server declines an update).
    pub server_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterState {
    /// An update is ready: accent circle-arrow-down.
    Ready,
    /// Installing: a spinner.
    Installing,
    /// Failed or repair required: danger circle-alert.
    Failed,
    /// App and server cannot talk: danger.
    Mismatch,
    /// Only after Check for Updates…: a check is running.
    Checking,
    /// Only after Check for Updates…: everything is current.
    UpToDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    Ready,
    Installing,
    Failed,
}

/// What a button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Later,
    Check,
    DownloadServer,
    UpdateApp,
    InstallServer,
    DeployServer,
    RetryServer,
    /// Server first, then the app.
    UpdateBoth,
    /// The same when the server's host deploys it: the app follows once the new server answers.
    DeployBoth,
    Copy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonSpec {
    pub label: String,
    pub action: Action,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowSpec {
    pub part: Part,
    /// "Desktop" or "Server": the popover sits in the sidebar, so a part is named in one word.
    pub title: String,
    pub from: Option<String>,
    pub to: Option<String>,
    /// A line under the versions: what to deploy, why it failed.
    pub hint: Option<String>,
    pub status: RowStatus,
    /// The row's own Update button (only when two parts update).
    pub action: Option<ButtonSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Danger,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopoverSpec {
    pub tone: Tone,
    pub title: String,
    pub rows: Vec<RowSpec>,
    pub note: Option<String>,
    pub buttons: Vec<ButtonSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateView {
    pub footer: FooterState,
    pub popover: PopoverSpec,
}

impl UpdateView {
    /// The footer button's tooltip.
    pub fn tooltip(&self) -> &'static str {
        match self.footer {
            FooterState::Ready => "Update available",
            FooterState::Installing => "Installing update",
            FooterState::Failed => "Update failed",
            FooterState::Mismatch => "App and server can't talk",
            FooterState::Checking => "Checking for updates",
            FooterState::UpToDate => "Updates",
        }
    }
}

fn parse(version: &str) -> Option<Version> {
    Version::parse(version.trim_start_matches('v')).ok()
}

/// `candidate` is a newer version than `current` (an unreadable version never is).
pub(crate) fn newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some(c), Some(cur)) => c.cmp_precedence(&cur).is_gt(),
        _ => false,
    }
}

fn button(label: &str, action: Action, primary: bool) -> ButtonSpec {
    ButtonSpec {
        label: label.to_owned(),
        action,
        primary,
    }
}

fn plural_bots(n: usize) -> String {
    if n == 1 {
        "1 bot is".to_owned()
    } else {
        format!("{n} bots are")
    }
}

/// What restarts, and how many bots are at work now.
fn restart_note(restarts: &str, working_bots: usize) -> String {
    if working_bots > 0 {
        format!(
            "{restarts} {} working right now.",
            plural_bots(working_bots)
        )
    } else {
        restarts.to_owned()
    }
}

/// Title, note and buttons when the app and the server both update from here: each row gets its
/// own Update, and the main button does both. `server` and `both` are the placement's actions.
fn both_updates(
    rows: &mut [RowSpec],
    server: Action,
    both: Action,
    working_bots: usize,
) -> (String, Option<String>, Vec<ButtonSpec>) {
    for row in rows {
        let action = match row.part {
            Part::App => Action::UpdateApp,
            Part::Server => server.clone(),
        };
        row.action = Some(button("Update", action, false));
    }
    (
        "2 updates".to_owned(),
        Some(restart_note("Server first, then the app.", working_bots)),
        vec![
            button("Later", Action::Later, false),
            button("Update Both", both, true),
        ],
    )
}

/// The newer app version, or `None` when the app is current or the latest is unknown.
fn app_target(inputs: &Inputs) -> Option<String> {
    inputs
        .app_latest
        .as_ref()
        .map(Version::to_string)
        .filter(|latest| newer(latest, &inputs.app_version))
}

fn app_row(inputs: &Inputs, to: Option<String>, status: RowStatus) -> RowSpec {
    let hint = match &inputs.app {
        AppPhase::Failed(message) => Some(message.clone()),
        AppPhase::Saved(path) => Some(format!("Saved to {path}. Open it to install.")),
        _ => None,
    };
    RowSpec {
        part: Part::App,
        title: APP_TITLE.to_owned(),
        from: Some(inputs.app_version.clone()),
        to,
        hint,
        status,
        action: None,
    }
}

/// Row names: one word each, so a row and its button fit the sidebar-wide popover.
const APP_TITLE: &str = "Desktop";
const SERVER_TITLE: &str = "Server";

fn server_row(
    inputs: &Inputs,
    to: Option<String>,
    hint: Option<String>,
    status: RowStatus,
) -> RowSpec {
    RowSpec {
        part: Part::Server,
        title: SERVER_TITLE.to_owned(),
        from: inputs.server_version.clone(),
        to,
        hint,
        status,
        action: None,
    }
}

/// What Settings › Server's Version row offers when the server has a newer version: the
/// version, whether the server already holds it, how it gets installed and the one button its
/// placement allows. The footer's [`decide`] reads the same placement, so the two agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerOffer {
    pub to: String,
    /// The server holds the update and installs it on request ("Update ready"); otherwise the
    /// release is only out ("Update available").
    pub ready: bool,
    /// What the button leaves to do, or why there is none.
    pub hint: Option<String>,
    pub action: Option<ButtonSpec>,
}

impl Inputs {
    pub fn app_block(&self) -> Option<String> {
        let version = app_target(self)?;
        let Some(app) = self.target_app else {
            return Some(format!(
                "Desktop {version} has no verified compatibility information. Check again later."
            ));
        };
        if self.placement == Some(ServerPlacement::AppBound) {
            return None;
        }
        if self.compat.is_some() || self.running.is_none() {
            return Some("Connect to a server to verify this desktop update.".into());
        }
        if !self.running.is_some_and(|server| server.supports(app)) {
            return Some(format!(
                "Desktop {version} requires API {} at level {}. Update the server first or use a compatible server.",
                app.api_version, app.api_level
            ));
        }
        None
    }

    pub fn can_pair(&self) -> bool {
        app_target(self).is_some()
            && self.compat.is_none()
            && self
                .target_server
                .zip(self.target_app)
                .is_some_and(|(server, app)| server.supports(app))
            && server_offer(self)
                .and_then(|offer| offer.action)
                .is_some_and(|b| matches!(b.action, Action::DeployServer | Action::InstallServer))
    }

    fn verified_server(&self, version: &str) -> bool {
        self.server_latest.is_some()
            && parse(version) == self.server_latest
            && self
                .target_server
                .is_some_and(|s| s.supports(super::Compatibility::desktop()))
    }

    fn release_problem(&self, offer: &ServerOffer) -> Option<String> {
        if self.placement == Some(ServerPlacement::AppBound) {
            return self.app_block();
        }
        if parse(&offer.to) != self.server_latest || self.target_server.is_none() {
            return Some(format!(
                "Cannot verify compatibility for server {}. Check again or ask the server administrator.",
                offer.to
            ));
        }
        (!self.verified_server(&offer.to)).then(||format!("Server {} does not support this app. Ask the administrator for a compatible server.",offer.to))
    }

    pub fn server_problem(&self) -> Option<String> {
        if self.placement == Some(ServerPlacement::AppBound) {
            return self.app_error.clone().or_else(|| self.app_block());
        }
        if self.server_work != ServerWork::Idle {
            return None;
        }
        if let Some(e) = self
            .server_error
            .as_ref()
            .or(self.server_check_error.as_ref())
        {
            return Some(e.clone());
        }
        if self.server_status.is_none() || self.server_version.as_deref().and_then(parse).is_none()
        {
            return Some("Server version unavailable.".into());
        }
        if self.placement == Some(ServerPlacement::Managed)
            && let Some(error) = self
                .server_status
                .as_ref()
                .and_then(|s| s.last_check.as_ref())
                .and_then(|c| c.error.as_ref())
        {
            return Some(format!("The server's last download check failed. {error}"));
        }
        if let Some(offer) = raw_offer(self) {
            return self.release_problem(&offer);
        }
        if self.server_latest.is_none() {
            return Some("Could not verify the latest server release.".into());
        }
        self.server_behind.then(||"The latest stable server does not meet this app’s requirements. Use a compatible Desktop build or ask the server administrator.".into())
    }

    pub fn server_pending(&self) -> bool {
        self.server_work == ServerWork::Installing
            || self.server_status.as_ref().is_some_and(|s| {
                s.hosted_update
                    .as_ref()
                    .map_or(s.apply_requested, |h| h.pending)
            })
    }

    pub fn offers(&self, action: &Action) -> bool {
        server_offer(self)
            .and_then(|o| o.action)
            .is_some_and(|a| a.action == *action)
    }

    pub fn recovery(&self) -> Option<ButtonSpec> {
        if self.server_work != ServerWork::Idle
            || self.server_pending()
            || self.server_error.is_some()
            || self.server_check_error.is_some()
            || self.placement != Some(ServerPlacement::Managed)
        {
            return None;
        }
        let s = self.server_status.as_ref()?;
        if s.interrupted_install.is_some() {
            Some(button(
                "Copy Repair Command",
                Action::Copy(REPAIR_COMMAND.into()),
                true,
            ))
        } else if let Some(failure) = &s.failure {
            if !self.verified_server(&failure.version) {
                return Some(button("Check Again", Action::Check, true));
            }
            Some(button("Retry Update", Action::RetryServer, true))
        } else {
            None
        }
    }
}

/// A single offer for Settings, the popover, the compatibility gate and execution.
pub fn server_offer(inputs: &Inputs) -> Option<ServerOffer> {
    let offer = raw_offer(inputs)?;
    inputs.release_problem(&offer).is_none().then_some(offer)
}

fn raw_offer(inputs: &Inputs) -> Option<ServerOffer> {
    if inputs.server_work != ServerWork::Idle
        || inputs.server_pending()
        || inputs.recovery().is_some()
        || inputs.server_error.is_some()
        || inputs.server_check_error.is_some()
    {
        return None;
    }
    let placement = inputs.placement.as_ref()?;
    if *placement == ServerPlacement::AppBound {
        return Some(ServerOffer {
            to: app_target(inputs)?,
            ready: true,
            hint: Some("Its server updates with the app.".into()),
            action: Some(button("Update Now", Action::UpdateApp, false)),
        });
    }
    let status = inputs.server_status.as_ref()?;
    let current = inputs.server_version.as_deref()?;
    let staged = status
        .staged
        .as_ref()
        .map(|s| s.version.clone())
        .filter(|v| newer(v, current));
    let latest = inputs
        .server_latest
        .as_ref()
        .map(Version::to_string)
        .filter(|v| newer(v, current));
    let (to, ready, hint, action) = match placement {
        ServerPlacement::AppBound => return None,
        ServerPlacement::Managed => {
            if let Some(to) = staged {
                (
                    to,
                    true,
                    None,
                    Some(button("Update Now", Action::InstallServer, false)),
                )
            } else {
                (
                    latest?,
                    false,
                    None,
                    Some(button("Download Update", Action::DownloadServer, false)),
                )
            }
        }
        ServerPlacement::Hosted { .. } if status.hosted_update.is_some() => (
            latest?,
            false,
            None,
            Some(button("Update Now", Action::DeployServer, false)),
        ),
        ServerPlacement::Hosted { image: true } => (latest?, false, None, None),
        ServerPlacement::Hosted { image: false } => (
            latest?,
            false,
            Some(format!(
                "Run {UPDATE_COMMAND} on the host, then restart the server."
            )),
            Some(button(
                "Copy Command",
                Action::Copy(UPDATE_COMMAND.to_owned()),
                false,
            )),
        ),
        ServerPlacement::Source => (latest.or(staged)?, false, Some(SOURCE_HINT.into()), None),
    };
    Some(ServerOffer {
        to,
        ready,
        hint,
        action,
    })
}

/// The update view for an actionable situation, or `None` when there is nothing to do.
pub fn decide(inputs: &Inputs) -> Option<UpdateView> {
    build_view(inputs, false)
}

fn build_view(inputs: &Inputs, open: bool) -> Option<UpdateView> {
    if let Some(issue) = inputs.compat {
        return Some(mismatch(inputs, issue));
    }
    if inputs.server_behind {
        return Some(server_behind(inputs));
    }

    let status = inputs.server_status.as_ref();
    let placement = inputs.placement.as_ref();
    let app_bound = placement == Some(&ServerPlacement::AppBound);
    let offer = server_offer(inputs);
    let server_action = offer
        .as_ref()
        .and_then(|o| o.action.as_ref())
        .map(|b| &b.action);
    let deploy = server_action == Some(&Action::DeployServer);
    let download = server_action == Some(&Action::DownloadServer);
    let hosted = status.is_some_and(|s| s.hosted_update.is_some());
    let interrupted = !hosted && status.is_some_and(|s| s.interrupted_install.is_some());

    let mut rows: Vec<RowSpec> = Vec::new();

    // The app (alone, or with its built-in server).
    let blocked = inputs.app_block();
    let pair = inputs.can_pair();
    let app_to = app_target(inputs).filter(|_| blocked.is_none() || pair);
    let app_failed =
        matches!(inputs.app, AppPhase::Failed(_)) && app_to.is_some() && blocked.is_none();
    if app_to.is_some() || app_failed || inputs.app == AppPhase::Working {
        let row_status = match &inputs.app {
            AppPhase::Working => RowStatus::Installing,
            AppPhase::Failed(_) if app_failed => RowStatus::Failed,
            _ => RowStatus::Ready,
        };
        rows.push(app_row(inputs, app_to, row_status));
    }

    // The server, when it updates apart from the app.
    if !app_bound {
        if inputs.server_pending() {
            let to = status
                .and_then(|s| s.staged.as_ref())
                .map(|s| s.version.clone());
            rows.push(server_row(inputs, to, None, RowStatus::Installing));
        } else if inputs.recovery().is_some() {
            if let Some(i) = status.and_then(|s| s.interrupted_install.as_ref()) {
                rows.push(server_row(
                    inputs,
                    Some(i.version.clone()),
                    Some(format!(
                        "Interrupted during {}. Run `{REPAIR_COMMAND}` on the host.",
                        i.phase
                    )),
                    RowStatus::Failed,
                ));
            } else if let Some(f) = status.and_then(|s| s.failure.as_ref()) {
                rows.push(server_row(
                    inputs,
                    Some(f.version.clone()),
                    Some(f.message.clone()),
                    RowStatus::Failed,
                ));
            }
        } else if let Some(o) = &offer
            && (open || (!deploy && placement != Some(&ServerPlacement::Source)))
            && !(deploy && (app_failed || inputs.app == AppPhase::Working))
        {
            rows.push(server_row(
                inputs,
                Some(o.to.clone()),
                o.hint.clone(),
                RowStatus::Ready,
            ));
        }
    }

    if rows.is_empty() {
        if let Some(reason) =
            blocked.or_else(|| raw_offer(inputs).and_then(|o| inputs.release_problem(&o)))
        {
            return Some(UpdateView {
                footer: FooterState::Failed,
                popover: PopoverSpec {
                    title: "Update unavailable".into(),
                    tone: Tone::Danger,
                    rows: vec![],
                    note: Some(reason),
                    buttons: vec![
                        button("Later", Action::Later, false),
                        button("Check Again", Action::Check, true),
                    ],
                },
            });
        }
        return None;
    }

    let any = |s: RowStatus| rows.iter().any(|r| r.status == s);
    let (footer, tone) = if any(RowStatus::Failed) {
        (FooterState::Failed, Tone::Danger)
    } else if any(RowStatus::Installing) {
        (FooterState::Installing, Tone::Accent)
    } else {
        (FooterState::Ready, Tone::Accent)
    };

    let ready_count = rows.iter().filter(|r| r.status == RowStatus::Ready).count();
    let hosted_copy = offer
        .as_ref()
        .and_then(|o| o.action.clone())
        .filter(|b| matches!(b.action, Action::Copy(_)))
        .map(|mut b| {
            b.primary = true;
            b
        });
    let bots = inputs.working_bots;
    let (title, mut note, mut buttons) = match footer {
        FooterState::Failed => {
            let primary = rows
                .iter()
                .find(|r| r.status == RowStatus::Failed)
                .and_then(|failed| match failed.part {
                    Part::App => Some(button("Try Again", Action::UpdateApp, true)),
                    Part::Server => inputs.recovery(),
                });
            let title = if interrupted {
                "Repair required"
            } else {
                "Update failed"
            };
            let mut buttons = vec![button("Later", Action::Later, false)];
            buttons.extend(primary);
            (title.to_owned(), None, buttons)
        }
        FooterState::Installing => (
            "Installing update".to_owned(),
            rows.iter()
                .any(|r| r.part == Part::Server)
                .then(|| "RushDino reconnects on its own.".to_owned()),
            vec![button("Close", Action::Later, false)],
        ),
        _ if app_bound => {
            let to = rows[0].to.clone().unwrap_or_default();
            (
                format!("RushDino {to} is ready"),
                Some(restart_note("The app and its server restart.", bots)),
                vec![
                    button("Later", Action::Later, false),
                    button("Restart to Update", Action::UpdateApp, true),
                ],
            )
        }
        _ if download => {
            let to = rows
                .last()
                .and_then(|r| r.to.as_deref())
                .unwrap_or_default();
            let title = format!("Server {to} is available");
            if ready_count >= 2 {
                rows[0].action = Some(button("Update", Action::UpdateApp, false));
            }
            (
                title,
                None,
                vec![
                    button("Later", Action::Later, false),
                    button("Download Update", Action::DownloadServer, true),
                ],
            )
        }
        _ if ready_count >= 2 && deploy => {
            both_updates(&mut rows, Action::DeployServer, Action::DeployBoth, bots)
        }
        _ if ready_count >= 2 && server_action == Some(&Action::InstallServer) => {
            both_updates(&mut rows, Action::InstallServer, Action::UpdateBoth, bots)
        }
        _ if ready_count >= 2 => {
            let primary = match hosted_copy.clone() {
                Some(copy) => {
                    for row in rows.iter_mut().filter(|r| r.part == Part::App) {
                        row.action = Some(button("Update", Action::UpdateApp, false));
                    }
                    copy
                }
                // Only the app installs from here (its host deploys the server, or nothing
                // can): the app's update is the main button, not a lone row button.
                None => button("Update App", Action::UpdateApp, true),
            };
            (
                "2 updates".to_owned(),
                None,
                vec![button("Later", Action::Later, false), primary],
            )
        }
        _ => {
            let row = &rows[0];
            let to = row.to.clone().unwrap_or_default();
            let (title, note, primary) = match (row.part, placement) {
                (Part::App, _) => (
                    format!("RushDino {to} is ready"),
                    Some(restart_note("The app restarts.", bots)),
                    Some(button("Update App", Action::UpdateApp, true)),
                ),
                (Part::Server, _) if deploy => (
                    format!("Server {to} is available"),
                    Some(restart_note("The server restarts.", bots)),
                    Some(button("Update Server", Action::DeployServer, true)),
                ),
                (Part::Server, Some(ServerPlacement::Managed)) => (
                    format!("Server {to} is ready"),
                    Some(restart_note("The server restarts.", bots)),
                    Some(button("Update Server", Action::InstallServer, true)),
                ),
                (Part::Server, _) => (
                    format!("Server {to} is available"),
                    None,
                    hosted_copy.clone(),
                ),
            };
            let mut buttons = vec![button("Later", Action::Later, false)];
            buttons.extend(primary);
            (title, note, buttons)
        }
    };

    if !pair {
        buttons.retain(|b| !matches!(b.action, Action::DeployBoth | Action::UpdateBoth));
    }
    if let Some(reason) = blocked {
        for row in rows.iter_mut().filter(|r| r.part == Part::App) {
            row.action = None;
        }
        note = Some(reason);
    } else if !pair && ready_count >= 2 && (deploy || server_action == Some(&Action::InstallServer))
    {
        note = Some("These versions cannot be installed together.".into());
    }
    Some(UpdateView {
        footer,
        popover: PopoverSpec {
            tone,
            title,
            rows,
            note,
            buttons,
        },
    })
}

fn mismatch(inputs: &Inputs, issue: CompatIssue) -> UpdateView {
    let (title, row, note, primary) = match issue {
        CompatIssue::ServerNeedsNewerApp => {
            let target = app_target(inputs);
            let action = target
                .as_ref()
                .filter(|_| inputs.app_block().is_none())
                .map(|_| button("Update App", Action::UpdateApp, true));
            (
                "Server needs a newer app",
                app_row(inputs, target, RowStatus::Failed),
                inputs.app_error.clone().unwrap_or_else(|| {
                    format!("This server no longer talks to app {}.", inputs.app_version)
                }),
                action,
            )
        }
        // The handshake can fail before we know the installation type. Never
        // suggest a CLI command based on another connection's cached status.
        CompatIssue::ServerTooOld => (
            "App needs a newer server",
            server_row(inputs, None, None, RowStatus::Failed),
            "Update the server on its host, then connect again.".into(),
            None,
        ),
    };
    UpdateView {
        footer: FooterState::Mismatch,
        popover: PopoverSpec {
            tone: Tone::Danger,
            title: title.to_owned(),
            rows: vec![row],
            note: Some(note),
            buttons: std::iter::once(button("Later", Action::Later, false))
                .chain(primary)
                .collect(),
        },
    }
}

/// The server is behind this app: one way to update it, the one its placement allows. The app
/// shows none of the server's data until then ([`crate::shell::updates::render_server_gate`]).
fn server_behind(inputs: &Inputs) -> UpdateView {
    let offer = server_offer(inputs);
    let updating = inputs.server_pending();
    let (hint, primary) = if updating {
        (
            Some("Updating. The server restarts, then this page closes.".to_owned()),
            None,
        )
    } else if inputs.server_work != ServerWork::Idle {
        (Some(inputs.server_work.label().into()), None)
    } else if inputs.placement == Some(ServerPlacement::AppBound) {
        (
            Some("Reinstall RushDino to update its built-in server.".into()),
            None,
        )
    } else if let Some(recovery) = inputs.recovery() {
        (
            Some("The previous installation needs attention.".into()),
            Some(recovery),
        )
    } else if let Some(offer) = &offer {
        let hint = offer.hint.clone().or_else(|| {
            offer
                .action
                .is_none()
                .then(|| "Ask the server administrator to deploy the compatible release.".into())
        });
        (
            hint,
            offer.action.clone().map(|mut b| {
                b.primary = true;
                if b.action == Action::InstallServer {
                    b.label = "Update Server".into();
                }
                b
            }),
        )
    } else if let Some(problem) = inputs.server_problem() {
        (
            Some(problem),
            Some(button("Retry Check", Action::Check, true)),
        )
    } else {
        (
            Some("No server release has what this app needs yet.".into()),
            None,
        )
    };
    let unavailable = offer.is_none() && !updating && inputs.recovery().is_none();
    let primary = if inputs.server_work == ServerWork::Idle
        && !updating
        && primary.as_ref().is_none_or(|b| b.action == Action::Check)
    {
        Some(button("Check Again", Action::Check, true))
    } else {
        primary
    };
    let to = offer.map(|o| o.to);
    let mut buttons = vec![button("Later", Action::Later, false)];
    buttons.extend(primary);
    UpdateView {
        footer: FooterState::Mismatch,
        popover: PopoverSpec {
            tone: Tone::Danger,
            title: if unavailable {
                "Server compatibility issue"
            } else {
                "Server needs an update"
            }
            .to_owned(),
            rows: vec![server_row(
                inputs,
                to,
                hint,
                if updating {
                    RowStatus::Installing
                } else {
                    RowStatus::Failed
                },
            )],
            note: Some(format!(
                "Desktop requires API level {}. Server reports {}.",
                super::Compatibility::desktop().api_level,
                inputs
                    .running
                    .map_or_else(|| "an unknown level".into(), |r| r.api_level.to_string())
            )),
            buttons,
        },
    }
}

/// Checks and failures are independent. Keep a verified update for either
/// component actionable even if the other release could not be checked.
pub fn present(inputs: &Inputs, open: bool, checking: bool) -> Option<UpdateView> {
    let view = build_view(inputs, open);
    if !open {
        return view;
    }
    let busy = checking || inputs.server_work != ServerWork::Idle;
    let mut view = view.unwrap_or_else(|| quiet(inputs, busy));
    if view.footer == FooterState::Mismatch || view.footer == FooterState::Installing {
        return Some(view);
    }
    if inputs.server_work != ServerWork::Idle && view.footer == FooterState::Checking {
        view.popover.title = inputs.server_work.label().into();
    }
    let mut errors = [inputs.app_error.clone(), inputs.server_problem()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    errors.dedup();
    if !errors.is_empty() && !busy {
        if view.footer == FooterState::UpToDate {
            view.footer = FooterState::Failed;
            view.popover.title = "Could not verify updates".into();
            view.popover.tone = Tone::Danger;
            view.popover
                .buttons
                .push(button("Retry Check", Action::Check, true));
        }
        if !view
            .popover
            .buttons
            .iter()
            .any(|b| b.action == Action::Check)
        {
            view.popover
                .buttons
                .insert(1, button("Retry Check", Action::Check, false));
        }
        let mut notes = errors;
        notes.extend(view.popover.note.take());
        view.popover.note = Some(notes.join(" "));
    }
    Some(view)
}

/// The open popover with nothing to do: a check running, or everything current.
fn quiet(inputs: &Inputs, checking: bool) -> UpdateView {
    let (footer, title) = if checking {
        (FooterState::Checking, "Checking for updates")
    } else {
        (FooterState::UpToDate, "RushDino is up to date")
    };
    let mut rows = vec![RowSpec {
        part: Part::App,
        title: APP_TITLE.to_owned(),
        from: Some(inputs.app_version.clone()),
        to: None,
        hint: None,
        status: RowStatus::Ready,
        action: None,
    }];
    if inputs.placement != Some(ServerPlacement::AppBound) && inputs.server_version.is_some() {
        rows.push(server_row(inputs, None, None, RowStatus::Ready));
    }
    UpdateView {
        footer,
        popover: PopoverSpec {
            tone: Tone::Neutral,
            title: title.to_owned(),
            rows,
            note: None,
            buttons: vec![button("Close", Action::Later, false)],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::UpdateMode;
    use crate::models::chat::{InterruptedInstallInfo, StagedUpdateInfo, UpdateFailureReceipt};

    fn status(managed: bool, staged: Option<&str>) -> UpdateStatusSnapshot {
        UpdateStatusSnapshot {
            hosted_update: None,
            current_version: "0.2.0".to_owned(),
            install_supported: managed,
            managed_service: managed,
            mode: Some(UpdateMode::Auto),
            effective_mode: UpdateMode::Auto,
            held_version: None,
            staged: staged.map(|v| StagedUpdateInfo {
                version: v.to_owned(),
                sha256: "00".to_owned(),
            }),
            last_check: None,
            last_update: None,
            failure: None,
            interrupted_install: None,
            apply_requested: false,
        }
    }

    fn set_latest(i: &mut Inputs, app: Option<&str>, server: Option<&str>) {
        i.app_latest = app.map(|v| Version::parse(v).unwrap());
        i.server_latest = server.map(|v| Version::parse(v).unwrap());
    }

    fn base() -> Inputs {
        Inputs {
            running: Some(super::super::Compatibility::desktop()),
            target_app: Some(super::super::Compatibility::desktop()),
            target_server: Some(super::super::Compatibility::desktop()),
            app_version: "0.2.0".to_owned(),
            app_error: None,
            server_check_error: None,
            server_work: ServerWork::Idle,
            app_latest: Some(Version::new(0, 2, 0)),
            server_latest: Some(Version::new(0, 2, 0)),
            server_version: Some("0.2.0".to_owned()),
            server_status: Some(status(true, None)),
            placement: Some(ServerPlacement::Managed),
            compat: None,
            server_behind: false,
            working_bots: 2,
            app: AppPhase::Idle,
            server_error: None,
        }
    }

    fn labels(view: &UpdateView) -> Vec<&str> {
        view.popover
            .buttons
            .iter()
            .map(|b| b.label.as_str())
            .collect()
    }

    #[test]
    fn nothing_to_show_when_everything_is_current() {
        assert_eq!(decide(&base()), None);
    }

    #[test]
    fn nothing_to_show_when_releases_are_unknown() {
        let mut i = base();
        set_latest(&mut i, None, None);
        assert_eq!(decide(&i), None);
        i.placement = None;
        i.server_status = None;
        assert_eq!(decide(&i), None);
    }

    #[test]
    fn hosted_deploy_offers_update_now_only_for_a_newer_release() {
        use crate::models::chat::HostedUpdateInfo;
        let mut i = base();
        let mut s = status(false, None);
        s.failure = Some(UpdateFailureReceipt {
            version: "9.0.0".into(),
            message: "old failure".into(),
            at: "2026-12-13".into(),
        });
        s.hosted_update = Some(HostedUpdateInfo {
            deployment_id: "old".into(),
            pending: false,
        });
        i.server_status = Some(s);
        i.placement = Some(ServerPlacement::Hosted { image: true });

        // The server already runs the latest release: up to date, and no Update now…
        set_latest(&mut i, None, Some("0.2.0"));
        assert_eq!(decide(&i), None);
        let view = present(&i, true, false).unwrap();
        assert_eq!(view.footer, FooterState::UpToDate);
        assert_eq!(view.popover.title, "RushDino is up to date");
        assert!(view.popover.rows.iter().all(|r| r.action.is_none()));
        // …not even beside an app update.
        set_latest(&mut i, Some("0.3.0"), Some("0.2.0"));
        let view = present(&i, true, false).unwrap();
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].part, Part::App);

        // A newer release: the footer stays quiet (the host follows the image), and the open
        // popover has that one update as its main button.
        set_latest(&mut i, None, Some("9.0.0"));
        assert_eq!(decide(&i), None);
        assert_eq!(present(&i, false, false), None);
        let view = present(&i, true, false).unwrap();
        assert_eq!(view.footer, FooterState::Ready);
        assert_eq!(view.popover.title, "Server 9.0.0 is available");
        let [row] = view.popover.rows.as_slice() else {
            panic!("one row: {:?}", view.popover.rows);
        };
        assert_eq!(row.part, Part::Server);
        assert_eq!(row.from.as_deref(), Some("0.2.0"));
        assert_eq!(row.to.as_deref(), Some("9.0.0"));
        assert_eq!(row.action, None);
        assert_eq!(labels(&view), ["Later", "Update Server"]);
        assert_eq!(view.popover.buttons[1].action, Action::DeployServer);

        // While it deploys: no button.
        set_latest(&mut i, None, Some("9.0.0"));
        i.server_status
            .as_mut()
            .unwrap()
            .hosted_update
            .as_mut()
            .unwrap()
            .pending = true;
        let view = present(&i, true, false).unwrap();
        assert_eq!(view.footer, FooterState::Installing);
        assert!(view.popover.rows.iter().all(|r| r.action.is_none()));
    }

    #[test]
    fn a_hosted_deploy_beside_an_app_update_reads_like_a_managed_server() {
        use crate::models::chat::HostedUpdateInfo;
        let mut managed = base();
        managed.server_status = Some(status(true, Some("0.2.1")));
        set_latest(&mut managed, Some("0.2.1"), Some("0.2.1"));
        let mut hosted = base();
        let mut s = status(false, None);
        s.hosted_update = Some(HostedUpdateInfo {
            deployment_id: "old".into(),
            pending: false,
        });
        hosted.server_status = Some(s);
        hosted.placement = Some(ServerPlacement::Hosted { image: true });
        set_latest(&mut hosted, Some("0.2.1"), Some("0.2.1"));

        let managed = present(&managed, true, false).unwrap();
        let view = present(&hosted, true, false).unwrap();
        assert_eq!(view.popover.title, managed.popover.title);
        assert_eq!(view.popover.note, managed.popover.note);
        assert_eq!(labels(&view), ["Later", "Update Both"]);
        assert_eq!(labels(&view), labels(&managed));
        assert_eq!(view.popover.buttons[1].action, Action::DeployBoth);
        let rows: Vec<_> = view
            .popover
            .rows
            .iter()
            .map(|r| {
                let action = r.action.as_ref().unwrap();
                (r.part, action.label.as_str(), action.action.clone())
            })
            .collect();
        assert_eq!(
            rows,
            [
                (Part::App, "Update", Action::UpdateApp),
                (Part::Server, "Update", Action::DeployServer),
            ]
        );

        // A failed request invalidates the server offer, but the app remains available.
        hosted.server_error = Some("The server is busy.".to_owned());
        let view = present(&hosted, true, false).unwrap();
        assert!(
            view.popover
                .note
                .as_deref()
                .unwrap()
                .contains("The server is busy.")
        );
        assert_eq!(labels(&view), ["Later", "Retry Check", "Update App"]);

        // While the app installs or failed, the server waits its turn.
        hosted.app = AppPhase::Working;
        let view = present(&hosted, true, false).unwrap();
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(labels(&view), ["Close"]);
    }

    #[test]
    fn hosted_update_field_is_optional_for_older_servers() {
        let json = r#"{"currentVersion":"0.2.0","installSupported":false,"managedService":false,"effectiveMode":"auto"}"#;
        let status: UpdateStatusSnapshot = serde_json::from_str(json).unwrap();
        assert!(status.hosted_update.is_none());
        let json = r#"{"currentVersion":"0.2.0","installSupported":false,"managedService":false,"effectiveMode":"auto","hostedUpdate":{"deploymentId":"abc","pending":true}}"#;
        let status: UpdateStatusSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(status.hosted_update.unwrap().deployment_id, "abc");
    }

    #[test]
    fn an_older_release_than_installed_is_not_an_update() {
        let mut i = base();
        set_latest(&mut i, Some("0.1.9"), Some("0.1.9"));
        assert_eq!(decide(&i), None);
    }

    #[test]
    fn only_a_verified_pair_can_upgrade_a_server_before_the_app() {
        let mut i = base();
        set_latest(&mut i, Some("0.3.0"), Some("0.2.1"));
        i.server_status = Some(status(true, Some("0.2.1")));
        i.target_app.as_mut().unwrap().api_level += 1;
        assert!(i.app_block().is_some());
        assert!(!i.can_pair());
        assert_eq!(labels(&decide(&i).unwrap()), ["Later", "Update Server"]);
        i.target_server = i.target_app;
        assert!(i.can_pair());
        let view = decide(&i).unwrap();
        assert_eq!(labels(&view), ["Later", "Update Both"]);
        assert!(view.popover.rows[0].action.is_none());
        i.target_app = None;
        assert!(!i.can_pair());
        assert!(i.app_block().is_some());
        i.target_server = None;
        assert!(server_offer(&i).is_none());
        assert_eq!(labels(&decide(&i).unwrap()), ["Later", "Check Again"]);
    }

    #[test]
    fn gate_rejects_insufficient_unknown_and_wrong_staged_releases() {
        let mut i = base();
        i.server_behind = true;
        set_latest(&mut i, None, Some("0.3.0"));
        i.server_status = Some(status(true, Some("0.2.1")));
        assert!(server_offer(&i).is_none());
        i.server_status = Some(status(true, None));
        for target in [
            None,
            Some(super::super::Compatibility {
                api_level: 1,
                ..super::super::Compatibility::desktop()
            }),
            Some(super::super::Compatibility {
                min_client_api_version: 4,
                api_version: 4,
                ..super::super::Compatibility::desktop()
            }),
        ] {
            i.target_server = target;
            let v = decide(&i).unwrap();
            assert_eq!(v.popover.title, "Server compatibility issue");
            assert_eq!(labels(&v), ["Later", "Check Again"]);
        }
    }

    #[test]
    fn managed_server_downloads_before_installing() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.0"), Some("0.2.1"));
        assert_eq!(labels(&decide(&i).unwrap()), ["Later", "Download Update"]);
    }

    #[test]
    fn two_updates_with_a_managed_server_update_server_then_app() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), Some("0.2.1"));
        i.server_status = Some(status(true, Some("0.2.1")));
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Ready);
        assert_eq!(view.popover.title, "2 updates");
        assert_eq!(view.popover.rows.len(), 2);
        assert_eq!(view.popover.rows[0].title, "Desktop");
        assert_eq!(view.popover.rows[1].title, "Server");
        assert_eq!(view.popover.rows[1].to.as_deref(), Some("0.2.1"));
        assert!(view.popover.rows.iter().all(|r| r.action.is_some()));
        assert_eq!(labels(&view), ["Later", "Update Both"]);
        assert_eq!(view.popover.buttons[1].action, Action::UpdateBoth);
        let note = view.popover.note.as_deref().unwrap();
        assert!(note.starts_with("Server first, then the app."));
        assert!(note.contains("2 bots are working"));
    }

    #[test]
    fn an_app_bound_server_is_one_row_with_restart_to_update() {
        let mut i = base();
        i.placement = Some(ServerPlacement::AppBound);
        set_latest(&mut i, Some("0.2.1"), Some("0.2.1"));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "RushDino 0.2.1 is ready");
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].title, "Desktop");
        assert_eq!(labels(&view), ["Later", "Restart to Update"]);
        assert_eq!(
            view.popover.note.as_deref(),
            Some("The app and its server restart. 2 bots are working right now.")
        );
    }

    #[test]
    fn an_app_bound_server_never_shows_its_own_row() {
        let mut i = base();
        i.placement = Some(ServerPlacement::AppBound);
        set_latest(&mut i, Some("0.2.0"), Some("0.2.1"));
        assert_eq!(decide(&i), None);
    }

    #[test]
    fn an_image_server_only_tells_that_a_new_release_is_out() {
        let mut i = base();
        i.placement = Some(ServerPlacement::Hosted { image: true });
        i.server_status = Some(status(false, None));
        set_latest(&mut i, Some("0.2.1"), Some("0.2.1"));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "2 updates");
        let server = &view.popover.rows[1];
        assert_eq!(server.title, "Server");
        assert_eq!(server.to.as_deref(), Some("0.2.1"));
        // Its host deploys the image (Railway follows `latest`): no tag to copy, no place.
        assert_eq!(server.hint, None);
        assert_eq!(server.action, None);
        // The app is the one thing to install here: its update is the main button.
        assert_eq!(view.popover.rows[0].action, None);
        assert_eq!(labels(&view), ["Later", "Update App"]);
        assert_eq!(view.popover.buttons[1].action, Action::UpdateApp);
    }

    #[test]
    fn a_host_that_is_not_managed_offers_the_update_command() {
        let mut i = base();
        i.placement = Some(ServerPlacement::Hosted { image: false });
        i.server_status = Some(status(false, None));
        set_latest(&mut i, Some("0.2.0"), Some("0.2.1"));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "Server 0.2.1 is available");
        assert_eq!(labels(&view), ["Later", "Copy Command"]);
        assert_eq!(
            view.popover.buttons[1].action,
            Action::Copy("rushdino upgrade".to_owned())
        );
    }

    #[test]
    fn a_single_managed_server_update_has_one_primary_button() {
        let mut i = base();
        set_latest(&mut i, None, Some("0.2.1"));
        i.server_status = Some(status(true, Some("0.2.1")));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "Server 0.2.1 is ready");
        assert_eq!(labels(&view), ["Later", "Update Server"]);
        assert_eq!(view.popover.rows[0].action, None);
    }

    #[test]
    fn a_single_app_update_has_one_primary_button() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), Some("0.2.0"));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "RushDino 0.2.1 is ready");
        assert_eq!(labels(&view), ["Later", "Update App"]);
    }

    #[test]
    fn installing_shows_a_spinner_state_without_update_buttons() {
        let mut i = base();
        let mut s = status(true, Some("0.2.1"));
        s.apply_requested = true;
        i.server_status = Some(s);
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Installing);
        assert_eq!(view.popover.rows[0].status, RowStatus::Installing);
        assert_eq!(labels(&view), ["Close"]);

        let mut i = base();
        i.server_work = ServerWork::Installing;
        i.server_status = Some(status(true, Some("0.2.1")));
        assert_eq!(decide(&i).unwrap().footer, FooterState::Installing);

        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), None);
        i.app = AppPhase::Working;
        assert_eq!(decide(&i).unwrap().footer, FooterState::Installing);
    }

    #[test]
    fn a_failed_server_update_offers_retry() {
        let mut i = base();
        set_latest(&mut i, None, Some("0.2.1"));
        let mut s = status(true, Some("0.2.1"));
        s.failure = Some(UpdateFailureReceipt {
            version: "0.2.1".to_owned(),
            message: "checksum mismatch".to_owned(),
            at: "2026-12-13T10:00:00Z".to_owned(),
        });
        i.server_status = Some(s);
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Failed);
        assert_eq!(view.popover.title, "Update failed");
        assert_eq!(
            view.popover.rows[0].hint.as_deref(),
            Some("checksum mismatch")
        );
        assert_eq!(labels(&view), ["Later", "Retry Update"]);
        assert_eq!(view.popover.buttons[1].action, Action::RetryServer);
    }

    #[test]
    fn an_interrupted_install_needs_repair_on_the_host() {
        let mut i = base();
        let mut s = status(true, None);
        s.interrupted_install = Some(InterruptedInstallInfo {
            version: "0.2.1".to_owned(),
            phase: "swap".to_owned(),
        });
        i.server_status = Some(s);
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Failed);
        assert_eq!(view.popover.title, "Repair required");
        assert_eq!(
            view.popover.buttons[1].action,
            Action::Copy("rushdino updates repair".to_owned())
        );
    }

    #[test]
    fn a_failed_app_update_can_be_tried_again() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), None);
        i.app = AppPhase::Failed("The download was cut off.".to_owned());
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Failed);
        assert_eq!(view.popover.buttons[1].action, Action::UpdateApp);
        assert_eq!(
            view.popover.rows[0].hint.as_deref(),
            Some("The download was cut off.")
        );
    }

    #[test]
    fn failed_handshake_cannot_authorize_an_app_install() {
        let mut i = base();
        i.compat = Some(CompatIssue::ServerNeedsNewerApp);
        i.server_status = None;
        i.server_version = None;
        set_latest(&mut i, Some("0.3.0"), None);
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Mismatch);
        assert_eq!(view.popover.title, "Server needs a newer app");
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].part, Part::App);
        assert_eq!(view.popover.rows[0].to.as_deref(), Some("0.3.0"));
        assert_eq!(labels(&view), ["Later"]);
    }

    #[test]
    fn incompatible_handshake_does_not_assume_a_cli_install() {
        let mut i = base();
        i.compat = Some(CompatIssue::ServerTooOld);
        i.placement = None;
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Mismatch);
        assert_eq!(view.popover.rows[0].part, Part::Server);
        assert_eq!(labels(&view), ["Later"]);
    }

    #[test]
    fn a_server_behind_the_app_offers_its_placements_one_way_to_update() {
        let mut i = base();
        i.server_behind = true;
        set_latest(&mut i, None, Some("0.2.1"));
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Mismatch);
        assert_eq!(view.popover.title, "Server needs an update");
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].part, Part::Server);
        assert_eq!(view.popover.rows[0].to.as_deref(), Some("0.2.1"));
        assert_eq!(labels(&view), ["Later", "Download Update"]);
        assert_eq!(view.popover.buttons[1].action, Action::DownloadServer);

        // A hosted image server: it runs the release once its host deploys it.
        i.placement = Some(ServerPlacement::Hosted { image: true });
        i.server_status = Some(status(false, None));
        let view = decide(&i).unwrap();
        assert_eq!(
            view.popover.rows[0].hint.as_deref(),
            Some("Ask the server administrator to deploy the compatible release.")
        );
        assert_eq!(labels(&view), ["Later", "Check Again"]);

        // A current server can still be incompatible.
        set_latest(&mut i, None, Some("0.2.0"));
        let view = decide(&i).unwrap();
        assert_eq!(labels(&view), ["Later", "Check Again"]);
        assert_eq!(
            view.popover.rows[0].hint.as_deref(),
            Some(
                "The latest stable server does not meet this app’s requirements. Use a compatible Desktop build or ask the server administrator."
            )
        );

        // The server inside the app updates with the app.
        i.placement = Some(ServerPlacement::AppBound);
        assert_eq!(labels(&decide(&i).unwrap()), ["Later", "Check Again"]);
    }

    #[test]
    fn a_server_behind_the_app_shows_its_update_running_without_a_second_button() {
        let mut i = base();
        i.server_behind = true;
        i.server_status = Some(status(true, Some("0.2.1")));
        if let Some(s) = i.server_status.as_mut() {
            s.apply_requested = true;
        }
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.rows[0].status, RowStatus::Installing);
        assert_eq!(labels(&view), ["Later"]);
        i.server_status = Some(status(true, None));
        i.server_work = ServerWork::Installing;
        assert_eq!(
            decide(&i).unwrap().popover.rows[0].status,
            RowStatus::Installing
        );
    }

    #[test]
    fn a_server_behind_the_app_wins_over_ordinary_updates() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), Some("0.2.1"));
        i.server_behind = true;
        assert_eq!(decide(&i).unwrap().popover.title, "Server needs an update");
    }

    #[test]
    fn mismatch_wins_over_every_other_state() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), Some("0.2.1"));
        i.compat = Some(CompatIssue::ServerNeedsNewerApp);
        assert_eq!(decide(&i).unwrap().footer, FooterState::Mismatch);
    }

    #[test]
    fn the_quiet_states_show_only_while_the_popover_is_open() {
        let i = base();
        assert_eq!(present(&i, false, false), None);
        let view = present(&i, true, false).unwrap();
        assert_eq!(view.footer, FooterState::UpToDate);
        assert_eq!(view.popover.rows.len(), 2);
        assert_eq!(
            present(&i, true, true).unwrap().footer,
            FooterState::Checking
        );
    }

    #[test]
    fn present_prefers_an_actionable_view() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), None);
        assert_eq!(present(&i, true, true).unwrap().footer, FooterState::Ready);
    }

    #[test]
    fn placement_follows_the_connection_and_the_server() {
        let managed = status(true, None);
        let plain = status(false, None);
        let railway = ServerHost {
            name: "web".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            version: "0.2.0".into(),
            platform: Some("Railway".into()),
        };
        assert_eq!(
            placement_for(true, None, None),
            Some(ServerPlacement::AppBound)
        );
        assert_eq!(placement_for(false, None, None), None);
        assert_eq!(
            placement_for(false, Some(&managed), None),
            Some(ServerPlacement::Managed)
        );
        assert_eq!(
            placement_for(false, Some(&plain), Some(&railway)),
            Some(ServerPlacement::Hosted { image: true })
        );
        // A release in its install location, run by hand: the command updates it.
        let mut by_hand = status(false, None);
        by_hand.install_supported = true;
        assert_eq!(
            placement_for(false, Some(&by_hand), None),
            Some(ServerPlacement::Hosted { image: false })
        );
        // Anywhere else (a build from source, a binary elsewhere) no release replaces it.
        assert_eq!(
            placement_for(false, Some(&plain), None),
            Some(ServerPlacement::Source)
        );
    }

    /// Settings › Server and the footer read one placement: each offers the action that
    /// installs there, and says "ready" only when the server holds the update.
    #[test]
    fn the_settings_offer_has_the_one_action_its_placement_allows() {
        let offer_for = |placement: ServerPlacement, status: UpdateStatusSnapshot| {
            let mut i = base();
            i.placement = Some(placement);
            i.server_status = Some(status);
            set_latest(&mut i, Some("0.2.1"), Some("0.2.1"));
            server_offer(&i)
        };
        let action = |offer: &Option<ServerOffer>| {
            offer
                .as_ref()
                .and_then(|o| o.action.as_ref())
                .map(|b| (b.label.clone(), b.action.clone()))
        };

        // A service holds the staged release and installs it.
        let managed = offer_for(ServerPlacement::Managed, status(true, Some("0.2.1")));
        assert!(managed.as_ref().is_some_and(|o| o.ready && o.to == "0.2.1"));
        assert_eq!(
            action(&managed),
            Some(("Update Now".into(), Action::InstallServer))
        );
        assert_eq!(
            action(&offer_for(ServerPlacement::Managed, status(true, None))),
            Some(("Download Update".into(), Action::DownloadServer))
        );

        // The app's own server comes with the app.
        let app = offer_for(ServerPlacement::AppBound, status(false, None));
        assert_eq!(action(&app), Some(("Update Now".into(), Action::UpdateApp)));

        // A server with a deploy integration: Update now, for the release that is out.
        let mut deploys = status(false, None);
        deploys.hosted_update = Some(crate::models::chat::HostedUpdateInfo {
            deployment_id: "d1".into(),
            pending: false,
        });
        let hosted = offer_for(ServerPlacement::Hosted { image: true }, deploys);
        assert!(
            hosted
                .as_ref()
                .is_some_and(|o| !o.ready && o.hint.is_none())
        );
        assert_eq!(
            action(&hosted),
            Some(("Update Now".into(), Action::DeployServer))
        );

        // An image without one: only the news, even if the server staged a release it can't
        // install; its host deploys the image.
        let image = offer_for(
            ServerPlacement::Hosted { image: true },
            status(false, Some("0.2.1")),
        );
        assert!(
            image
                .as_ref()
                .is_some_and(|o| !o.ready && o.to == "0.2.1" && o.hint.is_none())
        );
        assert_eq!(action(&image), None);

        // A release run by hand: the command, then a restart.
        let by_hand = offer_for(
            ServerPlacement::Hosted { image: false },
            status(false, None),
        );
        assert_eq!(
            action(&by_hand),
            Some((
                "Copy Command".into(),
                Action::Copy("rushdino upgrade".into())
            ))
        );

        // A build from source: the news and why there is no button.
        let source = offer_for(ServerPlacement::Source, status(false, Some("0.2.1")));
        assert!(source.as_ref().is_some_and(|o| !o.ready && o.to == "0.2.1"));
        assert_eq!(action(&source), None);
        assert_eq!(
            source.as_ref().and_then(|o| o.hint.as_deref()),
            Some(SOURCE_HINT)
        );

        // An offline staged file has no verified compatibility metadata.
        let mut offline = base();
        offline.placement = Some(ServerPlacement::Source);
        offline.server_status = Some(status(false, Some("0.2.1")));
        offline.server_latest = None;
        assert_eq!(server_offer(&offline), None);

        // Once the host runs the release it had downloaded, that file is no update: Up to date,
        // never "v0.2.1 → v0.2.1".
        let mut updated = base();
        updated.server_version = Some("0.2.1".into());
        updated.server_latest = Some(Version::new(0, 2, 1));
        for placement in [
            ServerPlacement::Managed,
            ServerPlacement::Hosted { image: true },
        ] {
            updated.placement = Some(placement);
            updated.server_status = Some(status(true, Some("0.2.1")));
            assert_eq!(server_offer(&updated), None);
        }

        // Nothing newer: no offer anywhere.
        let mut current = base();
        current.placement = Some(ServerPlacement::Source);
        current.server_status = Some(status(false, None));
        assert_eq!(server_offer(&current), None);
    }

    #[test]
    fn a_build_from_source_never_asks_for_an_update_it_cannot_take() {
        let mut i = base();
        i.placement = Some(ServerPlacement::Source);
        i.server_status = Some(status(false, Some("0.2.1")));
        set_latest(&mut i, Some("0.2.0"), Some("0.2.1"));
        // The footer stays quiet: nothing here would install it.
        assert_eq!(decide(&i), None);

        // Behind the app: the gate says how, with no button that can't work.
        i.server_behind = true;
        let view = decide(&i).unwrap();
        assert_eq!(labels(&view), ["Later", "Check Again"]);
        assert_eq!(view.popover.rows[0].hint.as_deref(), Some(SOURCE_HINT));
    }
}
