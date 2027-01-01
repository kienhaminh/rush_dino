//! Cross-platform OS service manager contract and runtime detection.
use std::path::Path;

use rushdino_common::Result;

/// Controls the background RushDino OS service (launchd on macOS, systemd user on Linux).
pub trait ServiceManager {
    fn is_running(&self) -> bool;
    fn install_and_start(
        &self,
        binary: &str,
        log: &str,
        working_dir: &Path,
        rushdino_home: &Path,
    ) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn status_line(&self) -> String;
}

/// Returns the service manager for the current operating system.
pub fn detect() -> Result<Box<dyn ServiceManager>> {
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(super::macos::LaunchdManager))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(super::linux::SystemdManager))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Err(rushdino_common::AppError::Validation(
            "background service management is only supported on macOS and Linux; use `rushdino start --foreground`".into(),
        ))
    }
}
