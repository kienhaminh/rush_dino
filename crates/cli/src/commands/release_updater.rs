//! Operator-driven installs of a chosen release over this executable.
//!
//! The download goes through the same verified staging as automatic updates: the exact platform
//! asset of a published release, checked against its published SHA-256 before it replaces
//! anything.

use std::path::Path;

use rushdino_common::{
    init,
    release_check::{self as release, ReleaseAction},
    updates::{self, ReleaseSelector, StagedUpdate},
    AppError, Result,
};

pub use rushdino_common::release_check::ReleaseChannel;

pub async fn upgrade(channel: ReleaseChannel, version: Option<String>) -> Result<String> {
    let selector = match channel {
        ReleaseChannel::Stable => ReleaseSelector::Stable,
        ReleaseChannel::Beta => ReleaseSelector::Beta,
        ReleaseChannel::Pinned => ReleaseSelector::Exact(version.ok_or_else(|| {
            AppError::Validation("upgrade --version requires a value".to_string())
        })?),
    };
    install(&selector, ReleaseAction::Upgrade, channel).await
}

pub async fn downgrade(version: String) -> Result<String> {
    install(
        &ReleaseSelector::Exact(version),
        ReleaseAction::Downgrade,
        ReleaseChannel::Pinned,
    )
    .await
}

async fn install(
    selector: &ReleaseSelector,
    action: ReleaseAction,
    channel: ReleaseChannel,
) -> Result<String> {
    let executable = std::env::current_exe()?.canonicalize()?;
    ensure_self_install_allowed(&executable)?;
    let home = init::default_home_dir();
    let staged = updates::stage_selected(&home, selector).await?;
    let result = install_staged(&staged, action, channel);
    let _ = std::fs::remove_file(&staged.path);
    result
}

fn install_staged(
    staged: &StagedUpdate,
    action: ReleaseAction,
    channel: ReleaseChannel,
) -> Result<String> {
    let current = release::current_version();
    let target = format!("v{}", staged.version);
    release::ensure_version_direction(current, &target, action)?;
    if staged.version == current {
        return Ok(format!(
            "Already up to date on v{current} ({})",
            release::release_channel_label(channel)
        ));
    }
    // Re-hash right before the swap: the staged file must still be the verified download.
    updates::verify_staged(staged)?;
    self_replace::self_replace(&staged.path)
        .map_err(|e| AppError::Agent(format!("failed to install {target}: {e}")))?;
    let label = match action {
        ReleaseAction::Upgrade => "Upgrade complete",
        ReleaseAction::Downgrade => "Downgrade complete",
    };
    Ok(format!(
        "{label}: previous=v{current} installed={target} channel={} (SHA-256 verified)",
        release::release_channel_label(channel)
    ))
}

/// Package managers and app bundles own their files; replacing one of their executables would
/// leave the package database or the bundle signature describing another binary.
fn ensure_self_install_allowed(executable: &Path) -> Result<()> {
    let owned_by = executable.components().find_map(|part| {
        let part = part.as_os_str().to_string_lossy();
        if part == "Cellar" || part == "Caskroom" {
            Some("Homebrew")
        } else if part.ends_with(".app") {
            Some("an app bundle")
        } else {
            None
        }
    });
    match owned_by {
        Some(owner) => Err(AppError::Validation(format!(
            "{} is managed by {owner}; update it there instead",
            executable.display()
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manager_and_bundle_executables_are_not_replaced() {
        for path in [
            "/opt/homebrew/Cellar/rushdino/0.1.3/bin/rushdino",
            "/usr/local/Caskroom/rushdino/0.1.3/rushdino",
            "/Applications/RushDino.app/Contents/MacOS/rushdino",
        ] {
            assert!(ensure_self_install_allowed(Path::new(path)).is_err(), "{path}");
        }
        assert!(ensure_self_install_allowed(Path::new("/usr/local/bin/rushdino")).is_ok());
    }
}
