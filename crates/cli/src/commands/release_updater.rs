//! Operator-driven installs of a chosen release over this executable.
//!
//! The download goes through the same verified staging as automatic updates: the exact platform
//! asset of a published release, checked against its published SHA-256 before it replaces
//! anything.

use std::path::Path;

use rushdino_common::{
    init,
    updates::{self, ReleaseAction, ReleaseSelector, StagedUpdate},
    AppError, Result,
};

pub use rushdino_common::updates::ReleaseChannel;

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
    let result = install_staged(&home, &staged, action, channel);
    let _ = std::fs::remove_file(&staged.path);
    result
}

fn install_staged(
    home: &Path,
    staged: &StagedUpdate,
    action: ReleaseAction,
    channel: ReleaseChannel,
) -> Result<String> {
    let current = updates::current_version();
    let target = format!("v{}", staged.version);
    updates::ensure_version_direction(current, &target, action)?;
    if staged.version == current {
        return Ok(format!(
            "Already up to date on v{current} ({})",
            updates::release_channel_label(channel)
        ));
    }
    // Re-hash right before the swap: the staged file must still be the verified download.
    updates::verify_staged(staged)?;
    self_replace::self_replace(&staged.path)
        .map_err(|e| AppError::Agent(format!("failed to install {target}: {e}")))?;
    update_hold_after_install(home, &staged.version, action, channel)?;
    let label = match action {
        ReleaseAction::Upgrade => "Upgrade complete",
        ReleaseAction::Downgrade => "Downgrade complete",
    };
    Ok(format!(
        "{label}: previous=v{current} installed={target} channel={} (SHA-256 verified)",
        updates::release_channel_label(channel)
    ))
}

fn update_hold_after_install(
    home: &Path,
    installed_version: &str,
    action: ReleaseAction,
    channel: ReleaseChannel,
) -> Result<()> {
    let mut settings = updates::read_settings(home)?;
    match (channel, action) {
        (ReleaseChannel::Pinned | ReleaseChannel::Beta, _) | (_, ReleaseAction::Downgrade) => {
            settings.held_version = Some(installed_version.to_owned());
        }
        (ReleaseChannel::Stable, ReleaseAction::Upgrade) => {
            settings.held_version = None;
        }
    }
    updates::write_settings(home, &settings)
}

/// Self-install reuses the shared install-layout contract (`updates::install_layout_supported`)
/// so package-manager, app-bundle, and debug binaries are never overwritten in place.
fn ensure_self_install_allowed(executable: &Path) -> Result<()> {
    ensure_self_install_allowed_with(
        executable,
        dirs::home_dir().as_deref(),
        updates::install_layout_supported(executable),
    )
}

fn ensure_self_install_allowed_with(
    executable: &Path,
    home: Option<&Path>,
    layout_supported: bool,
) -> Result<()> {
    if layout_supported && updates::install_location_supported(executable, home) {
        return Ok(());
    }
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
        None => Err(AppError::Validation(format!(
            "{} is not in a supported self-update install location (/usr/local/bin/rushdino or ~/.local/bin/rushdino)",
            executable.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manager_and_bundle_executables_are_not_replaced() {
        let home = Path::new("/home/operator");
        for path in [
            "/opt/homebrew/Cellar/rushdino/0.1.3/bin/rushdino",
            "/nix/store/package/bin/rushdino",
            "/usr/local/Caskroom/rushdino/0.1.3/rushdino",
            "/Applications/RushDino.app/Contents/MacOS/rushdino",
            "/opt/homebrew/bin/rushdino",
            "/tmp/target/debug/rushdino",
        ] {
            assert!(
                ensure_self_install_allowed_with(Path::new(path), Some(home), true).is_err(),
                "{path}"
            );
        }
        assert!(
            ensure_self_install_allowed(Path::new("/usr/local/bin/rushdino")).is_err(),
            "debug builds must not self-replace"
        );
        assert!(ensure_self_install_allowed_with(
            Path::new("/usr/local/bin/rushdino"),
            Some(home),
            true
        )
        .is_ok());
        assert!(ensure_self_install_allowed_with(
            Path::new("/home/operator/.local/bin/rushdino"),
            Some(home),
            true
        )
        .is_ok());
    }

    #[test]
    fn update_hold_after_install_sets_and_clears_held_version_while_preserving_mode() {
        let tmp = tempfile::tempdir().unwrap();
        updates::write_settings(
            tmp.path(),
            &updates::UpdateSettings {
                mode: Some(updates::UpdateMode::Download),
                held_version: None,
                ..Default::default()
            },
        )
        .unwrap();

        update_hold_after_install(
            tmp.path(),
            "1.4.0",
            ReleaseAction::Upgrade,
            ReleaseChannel::Pinned,
        )
        .unwrap();
        let saved = updates::read_settings(tmp.path()).unwrap();
        assert_eq!(saved.mode, Some(updates::UpdateMode::Download));
        assert_eq!(saved.held_version.as_deref(), Some("1.4.0"));

        update_hold_after_install(
            tmp.path(),
            "1.5.0-beta.1",
            ReleaseAction::Upgrade,
            ReleaseChannel::Beta,
        )
        .unwrap();
        assert_eq!(
            updates::read_settings(tmp.path())
                .unwrap()
                .held_version
                .as_deref(),
            Some("1.5.0-beta.1")
        );

        update_hold_after_install(
            tmp.path(),
            "1.3.9",
            ReleaseAction::Downgrade,
            ReleaseChannel::Stable,
        )
        .unwrap();
        assert_eq!(
            updates::read_settings(tmp.path())
                .unwrap()
                .held_version
                .as_deref(),
            Some("1.3.9")
        );

        update_hold_after_install(
            tmp.path(),
            "1.6.0",
            ReleaseAction::Upgrade,
            ReleaseChannel::Stable,
        )
        .unwrap();
        let cleared = updates::read_settings(tmp.path()).unwrap();
        assert_eq!(cleared.mode, Some(updates::UpdateMode::Download));
        assert_eq!(cleared.held_version, None);
    }
}
