//! Offline HTML screenshot rendering in a disposable browser process.
use std::{path::Path, process::Stdio, time::Duration};

use rushdino_common::{AppError, Result};

const RUNNER: &str = include_str!("preview_render/render.py");
const TIMEOUT: Duration = Duration::from_secs(30);

pub(super) async fn render(path: &Path, width: u32, height: u32) -> Result<Vec<u8>> {
    let profile = tempfile::tempdir()?;
    let mut command =
        tokio::process::Command::new(if cfg!(windows) { "python" } else { "python3" });
    command
        .arg("-I")
        .arg("-c")
        .arg(RUNNER)
        .arg(path)
        .arg(profile.path())
        .arg(width.to_string())
        .arg(height.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let child = command.spawn().map_err(|e| {
        AppError::Agent(format!("Could not start Python for HTML preview: {e}. Install Python 3 and its Playwright package with a local Chromium or Chrome browser."))
    })?;
    // Browser descendants must also be terminated on timeout or task cancellation.
    #[cfg(unix)]
    let _group = crate::process_group::ProcessGroup::new(child.id());
    let output = tokio::time::timeout(TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| AppError::Agent("HTML preview timed out after 30 seconds".into()))??;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        let detail: String = error.trim().chars().take(1200).collect();
        return Err(AppError::Agent(format!("HTML preview failed: {detail}")));
    }
    if !output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(AppError::Agent("HTML preview did not produce a PNG".into()));
    }
    Ok(output.stdout)
}
