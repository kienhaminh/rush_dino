//! Which footer state and which popover rows to show: pure functions of what is known, so every
//! case of the design (and "nothing to show") is a unit test.

use semver::Version;

use super::AppPhase;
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
    let image = host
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
    pub app_version: String,
    /// The newer desktop release that can be installed here, when known.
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
    /// A server install request is in flight.
    pub server_installing: bool,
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
fn newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some(c), Some(cur)) => c > cur,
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
            button("Update both", both, true),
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

/// The version the server would move to: its staged update when it installs itself, the
/// latest release when it cannot.
fn server_target(inputs: &Inputs) -> Option<String> {
    let current = inputs.server_version.as_deref()?;
    match inputs.placement.as_ref()? {
        // Nothing here can install it: the app updates with its server, a source build where
        // it was built.
        ServerPlacement::AppBound | ServerPlacement::Source => None,
        ServerPlacement::Managed => inputs
            .server_status
            .as_ref()
            .and_then(|s| s.staged.as_ref())
            .map(|s| s.version.clone())
            .filter(|staged| newer(staged, current)),
        ServerPlacement::Hosted { .. }
            if inputs
                .server_status
                .as_ref()
                .is_some_and(|s| s.hosted_update.is_some()) =>
        {
            None
        }
        ServerPlacement::Hosted { .. } => inputs
            .server_latest
            .as_ref()
            .map(Version::to_string)
            .filter(|latest| newer(latest, current)),
    }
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

/// The newer version for Settings › Server and the way to install it, or `None` when the server
/// is current or its version or placement is unknown.
pub fn server_offer(inputs: &Inputs) -> Option<ServerOffer> {
    let current = inputs.server_version.as_deref()?;
    // The latest release, or when it couldn't be looked up, the one the server's own check
    // downloaded although it can't install it.
    let latest = || {
        inputs
            .server_latest
            .as_ref()
            .map(Version::to_string)
            .or_else(|| {
                inputs
                    .server_status
                    .as_ref()
                    .and_then(|s| s.staged.as_ref())
                    .map(|s| s.version.clone())
            })
            .filter(|latest| newer(latest, current))
    };
    let deploys = inputs
        .server_status
        .as_ref()
        .is_some_and(|s| s.hosted_update.is_some());
    let offer = |to: String, ready: bool, hint: Option<String>, action: Option<ButtonSpec>| {
        Some(ServerOffer {
            to,
            ready,
            hint,
            action,
        })
    };
    match inputs.placement.as_ref()? {
        ServerPlacement::AppBound => offer(
            app_target(inputs)?,
            true,
            Some("Its server updates with the app.".to_owned()),
            Some(button("Update now", Action::UpdateApp, false)),
        ),
        ServerPlacement::Managed => offer(
            server_target(inputs)?,
            true,
            None,
            Some(button("Update now", Action::InstallServer, false)),
        ),
        ServerPlacement::Hosted { .. } if deploys => offer(
            latest()?,
            false,
            None,
            Some(button("Update now", Action::DeployServer, false)),
        ),
        // Its host deploys the new image (Railway follows `latest` on its own): only the news.
        ServerPlacement::Hosted { image: true } => offer(latest()?, false, None, None),
        ServerPlacement::Hosted { image: false } => offer(
            latest()?,
            false,
            Some(format!(
                "Run {UPDATE_COMMAND} on the host, then restart the server."
            )),
            Some(button(
                "Copy command",
                Action::Copy(UPDATE_COMMAND.to_owned()),
                false,
            )),
        ),
        ServerPlacement::Source => offer(latest()?, false, Some(SOURCE_HINT.to_owned()), None),
    }
}

/// The update view for an actionable situation, or `None` when there is nothing to do.
pub fn decide(inputs: &Inputs) -> Option<UpdateView> {
    if let Some(issue) = inputs.compat {
        return Some(mismatch(inputs, issue));
    }
    if inputs.server_behind {
        return Some(server_behind(inputs));
    }

    let status = inputs.server_status.as_ref();
    let placement = inputs.placement.as_ref();
    let app_bound = placement == Some(&ServerPlacement::AppBound);
    let managed = placement == Some(&ServerPlacement::Managed);
    let hosted = status.is_some_and(|s| s.hosted_update.is_some());
    let interrupted = !hosted && status.is_some_and(|s| s.interrupted_install.is_some());

    let mut rows: Vec<RowSpec> = Vec::new();

    // The app (alone, or with its built-in server).
    let app_to = app_target(inputs);
    let app_failed = matches!(inputs.app, AppPhase::Failed(_));
    if app_to.is_some() || app_failed || inputs.app == AppPhase::Working {
        let row_status = match &inputs.app {
            AppPhase::Working => RowStatus::Installing,
            AppPhase::Failed(_) => RowStatus::Failed,
            _ => RowStatus::Ready,
        };
        rows.push(app_row(inputs, app_to, row_status));
    }

    // The server, when it updates apart from the app.
    if !app_bound {
        if let Some(i) = status
            .filter(|_| !hosted)
            .and_then(|s| s.interrupted_install.as_ref())
        {
            let hint = format!(
                "Interrupted during {}. Run `{REPAIR_COMMAND}` on the host.",
                i.phase
            );
            rows.push(server_row(
                inputs,
                Some(i.version.clone()),
                Some(hint),
                RowStatus::Failed,
            ));
        } else if let Some(f) = status.filter(|_| !hosted).and_then(|s| s.failure.as_ref()) {
            rows.push(server_row(
                inputs,
                Some(f.version.clone()),
                Some(f.message.clone()),
                RowStatus::Failed,
            ));
        } else if status.is_some_and(|s| {
            (!hosted && s.apply_requested) || s.hosted_update.as_ref().is_some_and(|h| h.pending)
        }) || inputs.server_installing
        {
            let to = server_target(inputs).or_else(|| {
                if hosted {
                    return None;
                }
                status
                    .and_then(|s| s.staged.as_ref())
                    .map(|s| s.version.clone())
            });
            rows.push(server_row(inputs, to, None, RowStatus::Installing));
        } else if let Some(to) = server_target(inputs) {
            let hint = match placement {
                Some(ServerPlacement::Hosted { image: false }) => {
                    Some(format!("Run `{UPDATE_COMMAND}` on the host"))
                }
                _ => None,
            };
            rows.push(server_row(inputs, Some(to), hint, RowStatus::Ready));
        }
    }

    if rows.is_empty() {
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
    let hosted_copy: Option<ButtonSpec> = (|| {
        rows.iter()
            .find(|r| r.part == Part::Server && r.status == RowStatus::Ready)?;
        match placement? {
            ServerPlacement::Hosted { image: false } => Some(button(
                "Copy command",
                Action::Copy(UPDATE_COMMAND.to_owned()),
                true,
            )),
            _ => None,
        }
    })();

    let bots = inputs.working_bots;
    let (title, note, buttons) = match footer {
        FooterState::Failed => {
            let primary = rows
                .iter()
                .find(|r| r.status == RowStatus::Failed)
                .map(|failed| match failed.part {
                    Part::App => button("Try again", Action::UpdateApp, true),
                    Part::Server if interrupted => button(
                        "Copy repair command",
                        Action::Copy(REPAIR_COMMAND.to_owned()),
                        true,
                    ),
                    Part::Server if managed => button("Retry update", Action::RetryServer, true),
                    Part::Server => button(
                        "Copy command",
                        Action::Copy(UPDATE_COMMAND.to_owned()),
                        true,
                    ),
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
                    button("Restart to update", Action::UpdateApp, true),
                ],
            )
        }
        _ if ready_count >= 2 && managed => {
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
                None => button("Update app", Action::UpdateApp, true),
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
                    Some(button("Update app", Action::UpdateApp, true)),
                ),
                (Part::Server, Some(ServerPlacement::Managed)) => (
                    format!("Server {to} is ready"),
                    Some(restart_note("The server restarts.", bots)),
                    Some(button("Update server", Action::InstallServer, true)),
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
        CompatIssue::ServerNeedsNewerApp => (
            "Server needs a newer app",
            app_row(inputs, app_target(inputs), RowStatus::Failed),
            format!("This server no longer talks to app {}.", inputs.app_version),
            button("Update app", Action::UpdateApp, true),
        ),
        CompatIssue::ServerTooOld => (
            "App needs a newer server",
            server_row(
                inputs,
                inputs.server_latest.as_ref().map(Version::to_string),
                None,
                RowStatus::Failed,
            ),
            format!(
                "This server is older than app {}. Update it on its host, then connect again.",
                inputs.app_version
            ),
            button(
                "Copy command",
                Action::Copy(UPDATE_COMMAND.to_owned()),
                true,
            ),
        ),
    };
    UpdateView {
        footer: FooterState::Mismatch,
        popover: PopoverSpec {
            tone: Tone::Danger,
            title: title.to_owned(),
            rows: vec![row],
            note: Some(note),
            buttons: vec![button("Later", Action::Later, false), primary],
        },
    }
}

/// The server is behind this app: one way to update it, the one its placement allows. The app
/// shows none of the server's data until then ([`crate::shell::updates::render_server_gate`]).
fn server_behind(inputs: &Inputs) -> UpdateView {
    let current = inputs.server_version.as_deref();
    let latest = inputs
        .server_latest
        .as_ref()
        .map(Version::to_string)
        .filter(|latest| current.is_none_or(|current| newer(latest, current)));
    let deploys = inputs
        .server_status
        .as_ref()
        .is_some_and(|s| s.hosted_update.is_some());
    let hosted = matches!(inputs.placement, Some(ServerPlacement::Hosted { .. }));
    let updating = inputs.server_installing
        || inputs.server_status.as_ref().is_some_and(|s| {
            (!hosted && s.apply_requested) || s.hosted_update.as_ref().is_some_and(|h| h.pending)
        });
    let (to, hint, primary) = match inputs.placement.as_ref() {
        _ if updating => (
            latest,
            Some("Updating. The server restarts, then this page closes.".to_owned()),
            None,
        ),
        Some(ServerPlacement::AppBound) => (
            None,
            Some("Reinstall RushDino to update its built-in server.".to_owned()),
            None,
        ),
        Some(ServerPlacement::Managed) => {
            let staged = inputs
                .server_status
                .as_ref()
                .and_then(|s| s.staged.as_ref())
                .map(|s| s.version.clone());
            (
                staged.or(latest),
                None,
                Some(button("Update server", Action::InstallServer, true)),
            )
        }
        Some(ServerPlacement::Hosted { .. }) if deploys => (
            latest,
            None,
            Some(button("Update now", Action::DeployServer, true)),
        ),
        Some(ServerPlacement::Hosted { image: true }) => match latest {
            Some(latest) => (
                Some(latest),
                Some("This page closes once the server runs the new release.".to_owned()),
                None,
            ),
            None => (
                None,
                Some("No server release has what this app needs yet.".to_owned()),
                None,
            ),
        },
        Some(ServerPlacement::Source) => (latest, Some(SOURCE_HINT.to_owned()), None),
        Some(ServerPlacement::Hosted { image: false }) | None => (
            latest,
            Some(format!("Run `{UPDATE_COMMAND}` on the host.")),
            Some(button(
                "Copy command",
                Action::Copy(UPDATE_COMMAND.to_owned()),
                true,
            )),
        ),
    };
    let mut buttons = vec![button("Later", Action::Later, false)];
    buttons.extend(primary);
    UpdateView {
        footer: FooterState::Mismatch,
        popover: PopoverSpec {
            tone: Tone::Danger,
            title: "Server needs an update".to_owned(),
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
                "App {} needs a newer server to show its data.",
                inputs.app_version
            )),
            buttons,
        },
    }
}

/// [`decide`], plus what only shows while the popover is open: the two quiet states after Check
/// for Updates… (a check running, and "up to date"), the update of a server with a deploy
/// integration, and why the last server request did not go through. Such a server (Railway with
/// a deploy token) never moves the footer on its own, since its host follows the image anyway.
/// Its update reads like a managed server's: alone it is the main button, beside an app update
/// the main button does both.
pub fn present(inputs: &Inputs, open: bool, checking: bool) -> Option<UpdateView> {
    if !open {
        return decide(inputs);
    }
    let deploy_to = (!checking && !inputs.server_installing)
        .then(|| hosted_deploy_target(inputs))
        .flatten();
    let mut view = match (decide(inputs), deploy_to) {
        (Some(mut view), Some(to))
            if view.footer == FooterState::Ready
                && view.popover.rows.iter().all(|r| r.part == Part::App) =>
        {
            let popover = &mut view.popover;
            popover
                .rows
                .push(server_row(inputs, Some(to), None, RowStatus::Ready));
            (popover.title, popover.note, popover.buttons) = both_updates(
                &mut popover.rows,
                Action::DeployServer,
                Action::DeployBoth,
                inputs.working_bots,
            );
            view
        }
        (Some(view), _) => view,
        (None, Some(to)) => UpdateView {
            footer: FooterState::Ready,
            popover: PopoverSpec {
                tone: Tone::Accent,
                title: format!("Server {to} is available"),
                rows: vec![server_row(inputs, Some(to), None, RowStatus::Ready)],
                note: Some(restart_note("The server restarts.", inputs.working_bots)),
                buttons: vec![
                    button("Later", Action::Later, false),
                    button("Update server", Action::DeployServer, true),
                ],
            },
        },
        (None, None) => quiet(inputs, checking),
    };
    if let Some(error) = &inputs.server_error
        && let Some(row) = view.popover.rows.iter_mut().find(|r| {
            r.part == Part::Server
                && r.status == RowStatus::Ready
                && r.to.is_some()
                && r.hint.is_none()
        })
    {
        row.hint = Some(error.clone());
        row.status = RowStatus::Failed;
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

/// The newer release a server with a deploy integration can be moved to now, or `None` when it
/// already runs the latest release, has no integration, or is deploying.
fn hosted_deploy_target(inputs: &Inputs) -> Option<String> {
    let hosted = inputs.server_status.as_ref()?.hosted_update.as_ref()?;
    if hosted.pending {
        return None;
    }
    server_offer(inputs)
        .filter(|offer| {
            offer
                .action
                .as_ref()
                .is_some_and(|a| a.action == Action::DeployServer)
        })
        .map(|offer| offer.to)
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
            app_version: "0.2.0".to_owned(),
            app_latest: Some(Version::new(0, 2, 0)),
            server_latest: Some(Version::new(0, 2, 0)),
            server_version: Some("0.2.0".to_owned()),
            server_status: Some(status(true, None)),
            placement: Some(ServerPlacement::Managed),
            compat: None,
            server_behind: false,
            working_bots: 2,
            app: AppPhase::Idle,
            server_installing: false,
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
        assert_eq!(labels(&view), ["Later", "Update server"]);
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
        assert_eq!(labels(&view), ["Later", "Update both"]);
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

        // A server that declined says why on its row, and both can be tried again.
        hosted.server_error = Some("The server is busy.".to_owned());
        let view = present(&hosted, true, false).unwrap();
        let server = &view.popover.rows[1];
        assert_eq!(server.hint.as_deref(), Some("The server is busy."));
        assert_eq!(server.status, RowStatus::Failed);
        assert_eq!(labels(&view), ["Later", "Update both"]);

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
    fn nothing_to_show_before_a_managed_server_staged_its_update() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.0"), Some("0.2.1"));
        // A managed server fetches and stages its own update; until then there is no button.
        assert_eq!(decide(&i), None);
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
        assert_eq!(labels(&view), ["Later", "Update both"]);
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
        assert_eq!(labels(&view), ["Later", "Restart to update"]);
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
        assert_eq!(labels(&view), ["Later", "Update app"]);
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
        assert_eq!(labels(&view), ["Later", "Copy command"]);
        assert_eq!(
            view.popover.buttons[1].action,
            Action::Copy("rushdino upgrade".to_owned())
        );
    }

    #[test]
    fn a_single_managed_server_update_has_one_primary_button() {
        let mut i = base();
        i.server_status = Some(status(true, Some("0.2.1")));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "Server 0.2.1 is ready");
        assert_eq!(labels(&view), ["Later", "Update server"]);
        assert_eq!(view.popover.rows[0].action, None);
    }

    #[test]
    fn a_single_app_update_has_one_primary_button() {
        let mut i = base();
        set_latest(&mut i, Some("0.2.1"), Some("0.2.0"));
        let view = decide(&i).unwrap();
        assert_eq!(view.popover.title, "RushDino 0.2.1 is ready");
        assert_eq!(labels(&view), ["Later", "Update app"]);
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
        i.server_installing = true;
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
        assert_eq!(labels(&view), ["Later", "Retry update"]);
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
    fn a_server_that_needs_a_newer_app_blocks_with_one_action() {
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
        assert_eq!(labels(&view), ["Later", "Update app"]);
    }

    #[test]
    fn an_app_that_needs_a_newer_server_offers_the_server_command() {
        let mut i = base();
        i.compat = Some(CompatIssue::ServerTooOld);
        i.placement = None;
        let view = decide(&i).unwrap();
        assert_eq!(view.footer, FooterState::Mismatch);
        assert_eq!(view.popover.title, "App needs a newer server");
        assert_eq!(view.popover.rows[0].part, Part::Server);
        assert_eq!(
            view.popover.buttons[1].action,
            Action::Copy("rushdino upgrade".to_owned())
        );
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
        assert_eq!(labels(&view), ["Later", "Update server"]);
        assert_eq!(view.popover.buttons[1].action, Action::InstallServer);

        // A hosted image server: it runs the release once its host deploys it.
        i.placement = Some(ServerPlacement::Hosted { image: true });
        i.server_status = Some(status(false, None));
        let view = decide(&i).unwrap();
        assert_eq!(
            view.popover.rows[0].hint.as_deref(),
            Some("This page closes once the server runs the new release.")
        );
        assert_eq!(labels(&view), ["Later"]);

        // No release newer than the server yet: nothing to press but Later.
        set_latest(&mut i, None, Some("0.2.0"));
        let view = decide(&i).unwrap();
        assert_eq!(labels(&view), ["Later"]);
        assert_eq!(
            view.popover.rows[0].hint.as_deref(),
            Some("No server release has what this app needs yet.")
        );

        // The server inside the app updates with the app.
        i.placement = Some(ServerPlacement::AppBound);
        assert_eq!(labels(&decide(&i).unwrap()), ["Later"]);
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
        i.server_installing = true;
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
            Some(("Update now".into(), Action::InstallServer))
        );
        // Nothing staged yet: nothing to install, although a release is out.
        assert_eq!(
            offer_for(ServerPlacement::Managed, status(true, None)),
            None
        );

        // The app's own server comes with the app.
        let app = offer_for(ServerPlacement::AppBound, status(false, None));
        assert_eq!(action(&app), Some(("Update now".into(), Action::UpdateApp)));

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
            Some(("Update now".into(), Action::DeployServer))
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
                "Copy command".into(),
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

        // The release lookup failed: what the server's own check downloaded still counts.
        let mut offline = base();
        offline.placement = Some(ServerPlacement::Source);
        offline.server_status = Some(status(false, Some("0.2.1")));
        offline.server_latest = None;
        assert_eq!(server_offer(&offline).map(|o| o.to), Some("0.2.1".into()));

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
        assert_eq!(labels(&view), ["Later"]);
        assert_eq!(view.popover.rows[0].hint.as_deref(), Some(SOURCE_HINT));
    }
}
