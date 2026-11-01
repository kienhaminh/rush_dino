use std::{fs, path::PathBuf, process::Command};

use rushdino_common::{AppError, Result};

use super::ServiceManager;

const UNIT: &str = "rushdino";

pub struct SystemdManager;

impl SystemdManager {
    pub fn new() -> Self {
        Self
    }

    fn unit_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("systemd/user/rushdino.service")
    }

    fn unit_content(binary: &str, log: &str) -> String {
        let working_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let rushdino_home = std::env::var_os("RUSHDINO_HOME")
            .map(PathBuf::from)
            .map(|home| fs::canonicalize(&home).unwrap_or(home));
        super::systemd_unit::render(binary, log, &working_dir, rushdino_home.as_deref())
    }

    /// Keeps the user manager, and so the service, running without a login session.
    fn ensure_linger() {
        let Some(user) = std::env::var_os("USER").and_then(|u| u.into_string().ok()) else {
            return;
        };
        let lingering = Command::new("loginctl")
            .args(["show-user", &user, "--property=Linger", "--value"])
            .output()
            .is_ok_and(|o| super::systemd_unit::lingers(&String::from_utf8_lossy(&o.stdout)));
        if lingering {
            return;
        }
        let enabled = Command::new("loginctl")
            .args(["enable-linger", &user])
            .status()
            .is_ok_and(|status| status.success());
        if !enabled {
            eprintln!(
                "⚠ RushDino stops when you log out and does not start at boot until you run:\n    sudo loginctl enable-linger {user}"
            );
        }
    }
}

impl ServiceManager for SystemdManager {
    fn is_running(&self) -> bool {
        Command::new("systemctl")
            .args(["--user", "is-active", UNIT])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn install_and_start(&self, binary_path: &str, log_path: &str) -> Result<()> {
        // Always rewrite the unit file so the binary path stays current after rebuilds.
        let unit = Self::unit_path();
        if let Some(parent) = unit.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&unit, Self::unit_content(binary_path, log_path))?;

        // Reload systemd unit files so the new content is picked up.
        Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status()
            .map_err(|e| AppError::Agent(format!("systemctl daemon-reload failed: {e}")))?;

        // Stop any running instance so we always start fresh with the current binary.
        if self.is_running() {
            let _ = Command::new("systemctl")
                .args(["--user", "stop", UNIT])
                .status();
        }

        let status = Command::new("systemctl")
            .args(["--user", "enable", "--now", UNIT])
            .status()
            .map_err(|e| AppError::Agent(format!("systemctl enable failed: {e}")))?;

        if !status.success() {
            return Err(AppError::Agent(format!(
                "systemctl enable --now exited with status {status}"
            )));
        }

        Self::ensure_linger();
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let status = Command::new("systemctl")
            .args(["--user", "stop", UNIT])
            .status()
            .map_err(|e| AppError::Agent(format!("systemctl stop failed: {e}")))?;

        if !status.success() {
            return Err(AppError::Agent(format!(
                "systemctl stop exited with status {status}"
            )));
        }

        Ok(())
    }

    fn status_line(&self) -> String {
        Command::new("systemctl")
            .args(["--user", "status", UNIT])
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .take(5)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }
}
