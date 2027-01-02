//! Which footer state and which popover rows to show for desktop updates and server API
//! compatibility: pure functions of what is known.

use semver::Version;

use super::AppPhase;
use crate::client::backend::CompatIssue;

/// The part of the system a row is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    App,
    Server,
}

/// Everything the decision reads.
#[derive(Debug, Clone)]
pub struct Inputs {
    pub running: Option<super::Compatibility>,
    pub target_app: Option<super::Compatibility>,
    pub app_version: String,
    pub app_error: Option<String>,
    pub app_latest: Option<Version>,
    pub server_version: Option<String>,
    pub app_bound: bool,
    /// The connection failed because the app and server cannot talk.
    pub compat: Option<CompatIssue>,
    /// The server offers a lower API level than this app reads, so its data would be missing.
    pub server_behind: bool,
    /// Bots at work now, for the note about the restart.
    pub working_bots: usize,
    pub app: AppPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterState {
    /// An update is ready: accent circle-arrow-down.
    Ready,
    /// Installing: a spinner.
    Installing,
    /// Failed: danger circle-alert.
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
    UpdateApp,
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
    pub title: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub hint: Option<String>,
    pub status: RowStatus,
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

fn restart_note(restarts: &str, working_bots: usize) -> String {
    if working_bots == 1 {
        format!("{restarts} 1 bot is working right now.")
    } else if working_bots > 1 {
        format!("{restarts} {working_bots} bots are working right now.")
    } else {
        restarts.to_owned()
    }
}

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
        title: "Desktop".to_owned(),
        from: Some(inputs.app_version.clone()),
        to,
        hint,
        status,
        action: None,
    }
}

impl Inputs {
    pub fn app_block(&self) -> Option<String> {
        let version = app_target(self)?;
        let Some(app) = self.target_app else {
            return Some(format!(
                "Desktop {version} has no verified compatibility information. Check again later."
            ));
        };
        if self.app_bound {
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
}

/// The update view for an actionable situation, or `None` when there is nothing to do.
pub fn decide(inputs: &Inputs) -> Option<UpdateView> {
    if let Some(issue) = inputs.compat {
        return Some(mismatch(inputs, issue));
    }
    if inputs.server_behind {
        return Some(server_behind(inputs));
    }

    let blocked = inputs.app_block();
    let app_to = app_target(inputs).filter(|_| blocked.is_none());
    let app_failed =
        matches!(inputs.app, AppPhase::Failed(_)) && app_to.is_some() && blocked.is_none();

    if app_to.is_none() && !app_failed && inputs.app != AppPhase::Working {
        if let Some(reason) = blocked {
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

    let row_status = match &inputs.app {
        AppPhase::Working => RowStatus::Installing,
        AppPhase::Failed(_) if app_failed => RowStatus::Failed,
        _ => RowStatus::Ready,
    };
    let row = app_row(inputs, app_to.clone(), row_status);
    let bots = inputs.working_bots;

    let (footer, tone, title, note, buttons) = match row_status {
        RowStatus::Failed => (
            FooterState::Failed,
            Tone::Danger,
            "Update failed".to_owned(),
            None,
            vec![
                button("Later", Action::Later, false),
                button("Try Again", Action::UpdateApp, true),
            ],
        ),
        RowStatus::Installing => (
            FooterState::Installing,
            Tone::Accent,
            "Installing update".to_owned(),
            None,
            vec![button("Close", Action::Later, false)],
        ),
        RowStatus::Ready => {
            let to = app_to.unwrap_or_default();
            let restarts = if inputs.app_bound {
                "The app and its server restart."
            } else {
                "The app restarts."
            };
            (
                FooterState::Ready,
                Tone::Accent,
                format!("RushDino {to} is ready"),
                Some(restart_note(restarts, bots)),
                vec![
                    button("Later", Action::Later, false),
                    button("Restart to Update", Action::UpdateApp, true),
                ],
            )
        }
    };

    Some(UpdateView {
        footer,
        popover: PopoverSpec {
            tone,
            title,
            rows: vec![row],
            note,
            buttons,
        },
    })
}

fn mismatch(inputs: &Inputs, issue: CompatIssue) -> UpdateView {
    let (title, note, buttons) = match issue {
        CompatIssue::ServerNeedsNewerApp => {
            let can_update = app_target(inputs).is_some() && inputs.target_app.is_some();
            let buttons = if can_update {
                vec![
                    button("Later", Action::Later, false),
                    button("Update App", Action::UpdateApp, true),
                ]
            } else {
                vec![
                    button("Later", Action::Later, false),
                    button("Check Again", Action::Check, true),
                ]
            };
            (
                "App update required".to_owned(),
                Some("This server requires a newer version of RushDino Desktop.".to_owned()),
                buttons,
            )
        }
        CompatIssue::ServerTooOld => (
            "Server update required".to_owned(),
            Some("Update the connected RushDino server to a compatible version.".to_owned()),
            vec![button("Close", Action::Later, false)],
        ),
    };
    UpdateView {
        footer: FooterState::Mismatch,
        popover: PopoverSpec {
            tone: Tone::Danger,
            title,
            rows: vec![RowSpec {
                part: Part::Server,
                title: "Server".to_owned(),
                from: inputs.server_version.clone(),
                to: None,
                hint: None,
                status: RowStatus::Failed,
                action: None,
            }],
            note,
            buttons,
        },
    }
}

fn server_behind(inputs: &Inputs) -> UpdateView {
    UpdateView {
        footer: FooterState::Mismatch,
        popover: PopoverSpec {
            tone: Tone::Danger,
            title: "Server update required".to_owned(),
            rows: vec![RowSpec {
                part: Part::Server,
                title: "Server".to_owned(),
                from: inputs.server_version.clone(),
                to: None,
                hint: Some("This server speaks an older API level than this app.".to_owned()),
                status: RowStatus::Failed,
                action: None,
            }],
            note: Some("Update the server so RushDino Desktop can read its data.".to_owned()),
            buttons: vec![button("Check Again", Action::Check, true)],
        },
    }
}

/// What the footer shows: [`decide`], or (when the popover was opened with "Check for Updates…")
/// a quiet Checking / Up-to-date / Error card.
pub fn present(inputs: &Inputs, open: bool, checking: bool) -> Option<UpdateView> {
    if let Some(view) = decide(inputs) {
        return Some(view);
    }
    if !open {
        return None;
    }
    if checking {
        return Some(UpdateView {
            footer: FooterState::Checking,
            popover: PopoverSpec {
                tone: Tone::Neutral,
                title: "Checking for updates".to_owned(),
                rows: vec![],
                note: None,
                buttons: vec![button("Close", Action::Later, false)],
            },
        });
    }
    if let Some(error) = &inputs.app_error {
        return Some(UpdateView {
            footer: FooterState::Failed,
            popover: PopoverSpec {
                tone: Tone::Danger,
                title: "Couldn't check for updates".to_owned(),
                rows: vec![],
                note: Some(error.clone()),
                buttons: vec![
                    button("Close", Action::Later, false),
                    button("Check Again", Action::Check, true),
                ],
            },
        });
    }
    Some(UpdateView {
        footer: FooterState::UpToDate,
        popover: PopoverSpec {
            tone: Tone::Neutral,
            title: "RushDino is up to date".to_owned(),
            rows: vec![],
            note: Some(format!("Desktop {}", inputs.app_version)),
            buttons: vec![
                button("Close", Action::Later, false),
                button("Check Again", Action::Check, true),
            ],
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::updates::Compatibility;

    fn base_inputs() -> Inputs {
        Inputs {
            running: Some(Compatibility::desktop()),
            target_app: Some(Compatibility::desktop()),
            app_version: "0.2.0".to_owned(),
            app_error: None,
            app_latest: None,
            server_version: Some("0.2.0".to_owned()),
            app_bound: true,
            compat: None,
            server_behind: false,
            working_bots: 0,
            app: AppPhase::Idle,
        }
    }

    #[test]
    fn ready_desktop_update_shows_restart_action() {
        let mut inputs = base_inputs();
        inputs.app_latest = Some(Version::new(0, 3, 0));
        let view = decide(&inputs).unwrap();
        assert_eq!(view.footer, FooterState::Ready);
        assert_eq!(view.popover.rows.len(), 1);
        assert_eq!(view.popover.rows[0].part, Part::App);
        assert_eq!(
            view.popover.buttons.last().unwrap().action,
            Action::UpdateApp
        );
    }

    #[test]
    fn incompatible_desktop_release_is_blocked_for_unbundled_server() {
        let mut inputs = base_inputs();
        inputs.app_bound = false;
        inputs.app_latest = Some(Version::new(0, 3, 0));
        inputs.target_app = Some(Compatibility {
            api_level: Compatibility::desktop().api_level + 1,
            ..Compatibility::desktop()
        });
        assert!(inputs.app_block().is_some());
        let view = decide(&inputs).unwrap();
        assert_eq!(view.footer, FooterState::Failed);
    }

    #[test]
    fn quiet_states_only_appear_when_popover_is_open() {
        let inputs = base_inputs();
        assert!(present(&inputs, false, false).is_none());
        assert_eq!(
            present(&inputs, true, true).unwrap().footer,
            FooterState::Checking
        );
        assert_eq!(
            present(&inputs, true, false).unwrap().footer,
            FooterState::UpToDate
        );
    }
}
