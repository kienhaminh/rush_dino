//! Linux systemd user unit generation and `systemctl --user` service control.
use std::path::Path;

/// Renders a systemd user service unit that runs `rushdino start --foreground`.
pub fn render_unit(
    binary: &str,
    log: &str,
    working_dir: &Path,
    rushdino_home: Option<&Path>,
) -> String {
    let env_line = rushdino_home
        .map(|home| format!("Environment=\"RUSHDINO_HOME={}\"\n", home.display()))
        .unwrap_or_default();

    format!(
        "[Unit]\n\
Description=RushDino Server\n\
After=network-online.target\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart={binary} start --foreground\n\
WorkingDirectory={}\n\
{env_line}\
Restart=on-failure\n\
RestartSec=3\n\
StandardOutput=append:{log}\n\
StandardError=append:{log}\n\
\n\
[Install]\n\
WantedBy=default.target\n",
        working_dir.display()
    )
}

#[cfg(target_os = "linux")]
mod runtime {
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
    };

    use rushdino_common::{AppError, Result};

    use super::render_unit;
    use crate::{
        constants::{LINUX_SERVICE_UNIT, LINUX_UNIT_REL_PATH},
        service::ServiceManager,
    };

    pub struct SystemdManager;

    impl SystemdManager {
        fn unit_path() -> Result<PathBuf> {
            let config = dirs::config_dir().ok_or_else(|| {
                AppError::Agent("cannot resolve config directory for systemd user unit".into())
            })?;
            Ok(config.join(LINUX_UNIT_REL_PATH))
        }

        fn systemctl(args: &[&str]) -> Result<()> {
            let out = Command::new("systemctl")
                .arg("--user")
                .args(args)
                .output()?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                return Err(AppError::Agent(format!(
                    "systemctl --user {} failed: {stderr}",
                    args.join(" ")
                )));
            }
            Ok(())
        }
    }

    impl ServiceManager for SystemdManager {
        fn is_running(&self) -> bool {
            Command::new("systemctl")
                .args(["--user", "is-active", "--quiet", LINUX_SERVICE_UNIT])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        }

        fn install_and_start(
            &self,
            binary: &str,
            log: &str,
            working_dir: &Path,
            rushdino_home: &Path,
        ) -> Result<()> {
            let unit_path = Self::unit_path()?;
            if let Some(parent) = unit_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let unit = render_unit(binary, log, working_dir, Some(rushdino_home));
            fs::write(&unit_path, unit)?;

            Self::systemctl(&["daemon-reload"])?;
            Self::systemctl(&["enable", "--now", LINUX_SERVICE_UNIT])?;
            Self::systemctl(&["restart", LINUX_SERVICE_UNIT])
        }

        fn stop(&self) -> Result<()> {
            if !self.is_running() {
                return Ok(());
            }
            Self::systemctl(&["stop", LINUX_SERVICE_UNIT])
        }

        fn status_line(&self) -> String {
            if self.is_running() {
                format!("systemd ({LINUX_SERVICE_UNIT}): running")
            } else {
                format!("systemd ({LINUX_SERVICE_UNIT}): stopped")
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use runtime::SystemdManager;
