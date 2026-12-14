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

use super::SettingsView;
use super::components::DotTone;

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
