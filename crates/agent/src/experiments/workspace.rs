//! A Trial's own copy of the Project folder.
use std::path::Path;

use rushdino_common::{AppError, RefusalKind, Result};

use super::refused;

pub const CODE_UNSUPPORTED_SNAPSHOT: &str = "unsupported_snapshot";

#[cfg(target_os = "macos")]
const CLONE_ARGS: [&str; 2] = ["-c", "-R"];
#[cfg(not(target_os = "macos"))]
const CLONE_ARGS: [&str; 2] = ["-R", "--reflink=auto"];

/// Clones `source` to `dest` copy-on-write; without a source, `dest` starts empty.
pub(crate) async fn fork_workspace(source: Option<&Path>, dest: &Path) -> Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| AppError::Agent(format!("no parent for {}", dest.display())))?;
    tokio::fs::create_dir_all(parent).await?;
    let Some(source) = source else {
        tokio::fs::create_dir_all(dest).await?;
        return Ok(());
    };
    let output = tokio::process::Command::new("cp")
        .args(CLONE_ARGS)
        .arg(source)
        .arg(dest)
        .output()
        .await?;
    if !output.status.success() {
        let _ = tokio::fs::remove_dir_all(dest).await;
        return Err(refused(
            RefusalKind::Invalid,
            CODE_UNSUPPORTED_SNAPSHOT,
            format!(
                "cannot clone {}: {}",
                source.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(())
}
