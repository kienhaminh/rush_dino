//! macOS LaunchAgent plist generation and `launchctl` service control.
use std::path::Path;

use crate::constants::MACOS_SERVICE_LABEL;

/// Renders the LaunchAgent property list that runs `rushdino start --foreground`.
pub fn render_plist(binary: &str, log: &str, working_dir: &Path, rushdino_home: &Path) -> String {
    let binary = xml_escape(binary);
    let log = xml_escape(log);
    let working_dir = xml_escape(&working_dir.display().to_string());
    let home = xml_escape(&rushdino_home.display().to_string());

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>{MACOS_SERVICE_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{binary}</string><string>start</string><string>--foreground</string>
    </array>
    <key>WorkingDirectory</key><string>{working_dir}</string>
    <key>EnvironmentVariables</key>
    <dict>
        <key>RUSHDINO_HOME</key><string>{home}</string>
    </dict>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key><true/>
    <key>StandardOutPath</key><string>{log}</string>
    <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#
    )
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "macos")]
mod runtime {
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
    };

    use rushdino_common::{AppError, Result};

    use super::render_plist;
    use crate::{
        constants::{MACOS_PLIST_REL_PATH, MACOS_SERVICE_LABEL},
        service::ServiceManager,
    };

    pub struct LaunchdManager;

    impl LaunchdManager {
        fn plist_path() -> Result<PathBuf> {
            let home = dirs::home_dir().ok_or_else(|| {
                AppError::Agent("cannot resolve user home directory for LaunchAgent".into())
            })?;
            Ok(home.join(MACOS_PLIST_REL_PATH))
        }

        fn domain() -> Result<String> {
            let out = Command::new("id").arg("-u").output()?;
            if !out.status.success() {
                return Err(AppError::Agent("failed to resolve current user uid".into()));
            }
            let uid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            Ok(format!("gui/{uid}"))
        }

        fn target() -> Result<String> {
            Ok(format!("{}/{MACOS_SERVICE_LABEL}", Self::domain()?))
        }
    }

    impl ServiceManager for LaunchdManager {
        fn is_running(&self) -> bool {
            let Ok(target) = Self::target() else {
                return false;
            };
            Command::new("launchctl")
                .args(["print", &target])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }

        fn install_and_start(
            &self,
            binary: &str,
            log: &str,
            working_dir: &Path,
            rushdino_home: &Path,
        ) -> Result<()> {
            let plist_path = Self::plist_path()?;
            if let Some(parent) = plist_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let plist = render_plist(binary, log, working_dir, rushdino_home);
            fs::write(&plist_path, plist)?;

            let domain = Self::domain()?;
            let target = Self::target()?;
            let _ = Command::new("launchctl")
                .args(["bootout", &target])
                .output();

            let out = Command::new("launchctl")
                .args(["bootstrap", &domain, &plist_path.display().to_string()])
                .output()?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                return Err(AppError::Agent(format!(
                    "launchctl bootstrap failed: {stderr}"
                )));
            }
            Ok(())
        }

        fn stop(&self) -> Result<()> {
            let target = Self::target()?;
            let out = Command::new("launchctl")
                .args(["bootout", &target])
                .output()?;
            if !out.status.success() && self.is_running() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                return Err(AppError::Agent(format!(
                    "launchctl bootout failed: {stderr}"
                )));
            }
            Ok(())
        }

        fn status_line(&self) -> String {
            if self.is_running() {
                format!("launchd ({MACOS_SERVICE_LABEL}): running")
            } else {
                format!("launchd ({MACOS_SERVICE_LABEL}): stopped")
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use runtime::LaunchdManager;
