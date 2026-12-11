//! Installation handoff for verified desktop release artifacts.
//!
//! The caller owns verification of the downloaded artifact and quits only for
//! `InstallOutcome::Restart`. Downloads and errors leave the current process running.

#[cfg(target_os = "macos")]
use anyhow::bail;
use anyhow::{Context, Result};

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod portable;

/// The result of preparing a verified desktop release.
#[derive(Debug)]
pub enum InstallOutcome {
    /// Quit the current process so the replacement can launch.
    Restart,
    /// Automatic installation is unavailable; the artifact was saved here.
    Downloaded(std::path::PathBuf),
}

/// Prepare a verified release; only `Restart` means the app should exit.
pub fn install(download: tempfile::TempPath, version: &str) -> Result<InstallOutcome> {
    #[cfg(target_os = "macos")]
    {
        macos::install(download, version)
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        portable::install(download, version)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        manual_download(download, version)
    }
}

fn manual_download(download: tempfile::TempPath, version: &str) -> Result<InstallOutcome> {
    let directory =
        dirs::download_dir().context("Cannot locate your Downloads folder to save the update")?;
    save_verified_download(download, version, &directory)
}

fn save_verified_download(
    download: tempfile::TempPath,
    version: &str,
    directory: &std::path::Path,
) -> Result<InstallOutcome> {
    use std::io::Write;

    let extension = if cfg!(target_os = "windows") {
        "exe"
    } else if cfg!(target_os = "macos") {
        "zip"
    } else {
        "tar.gz"
    };
    // A generated filename avoids overwriting a user's existing download and treats
    // the release version as data, not as a path.
    let safe_version: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
        .take(80)
        .collect();
    let path = directory.join(format!(
        "RushDino-{safe_version}-{}.{}",
        uuid::Uuid::new_v4(),
        extension
    ));
    let mut source = std::fs::File::open(&download).context("Cannot read verified update")?;
    let mut destination = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("Cannot save update in {}", directory.display()))?;
    if let Err(error) = std::io::copy(&mut source, &mut destination)
        .and_then(|_| destination.flush())
        .and_then(|_| destination.sync_all())
    {
        drop(destination);
        let _ = std::fs::remove_file(&path);
        return Err(error).context("Cannot save verified update");
    }
    Ok(InstallOutcome::Downloaded(path))
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    const BUNDLE_ID: &str = "ai.rushdino.desktop";
    // This script receives paths only as positional arguments, never shell source.
    // The old bundle remains in the same-volume staging directory until `open`
    // accepts the replacement. If waiting or relaunch fails, restore it.
    const HANDOFF: &str = r#"
original=$1
backup=$2
stage=$3
pid=$4
count=0
while kill -0 "$pid" 2>/dev/null; do
  if [ "$count" -ge 120 ]; then
    mv "$original" "$stage/failed.app" && mv "$backup" "$original"
    exit 1
  fi
  sleep 1
  count=$((count + 1))
done
if "$5" -n "$original"; then
  rm -rf "$stage"
else
  if mv "$original" "$stage/failed.app" && mv "$backup" "$original"; then
    "$5" -n "$original" || true
  fi
fi
"#;

    pub(super) fn install(download: tempfile::TempPath, version: &str) -> Result<InstallOutcome> {
        let executable = std::env::current_exe().context("Cannot locate the running app")?;
        install_from(
            &executable,
            download,
            version,
            Path::new("/usr/bin/open"),
            std::process::id(),
        )
    }

    pub(super) fn install_from(
        executable: &Path,
        download: tempfile::TempPath,
        version: &str,
        launcher: &Path,
        pid: u32,
    ) -> Result<InstallOutcome> {
        let bundle = match installed_bundle(executable) {
            Ok(bundle) => bundle,
            Err(_) => return manual_download(download, version),
        };
        validate_bundle(&bundle, None)
            .context("The running app is not an installed RushDino bundle")?;
        let parent = bundle
            .parent()
            .context("App bundle has no parent directory")?;
        if parent.ancestors().any(|dir| dir.join(".git").exists()) {
            bail!("Automatic updates cannot replace an app inside a developer checkout");
        }
        let stage = match tempfile::Builder::new()
            .prefix(".rushdino-update-")
            .tempdir_in(parent)
        {
            Ok(stage) => stage,
            Err(_) => return manual_download(download, version),
        };
        let status = Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(&download)
            .arg(stage.path())
            .status()
            .context("Cannot extract the update")?;
        if !status.success() {
            bail!("Cannot extract the update archive");
        }
        let replacement = stage.path().join("RushDino.app");
        validate_bundle(&replacement, Some(version))
            .context("The downloaded app bundle is invalid")?;
        if !replacement.join("Contents/Resources/rushdino").is_file() {
            bail!("The downloaded app does not include its bundled server");
        }
        let status = Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&replacement)
            .status()
            .context("Cannot verify the downloaded app signature")?;
        if !status.success() {
            bail!("The downloaded app signature is invalid");
        }
        // Keep an app at its installed path even if the process stops mid-update.
        // After the swap the staged path holds the original bundle for rollback.
        if swap_bundles(&bundle, &replacement).is_err() {
            return manual_download(download, version);
        }
        let child = Command::new("/bin/sh")
            .arg("-c")
            .arg(HANDOFF)
            .arg("rushdino-update")
            .arg(&bundle)
            .arg(&replacement)
            .arg(stage.path())
            .arg(pid.to_string())
            .arg(launcher)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(error) = child {
            if let Err(restore) = swap_bundles(&bundle, &replacement) {
                let stage_path = stage.keep();
                bail!(
                    "Cannot start update handoff: {error}; restoring the app also failed: {restore}. Previous app is at {}",
                    stage_path.join("RushDino.app").display()
                );
            }
            return Err(error)
                .context("Cannot start update handoff; the previous app was restored");
        }
        // The child owns cleanup from here. It waits until this process exits.
        let _ = stage.keep();
        Ok(InstallOutcome::Restart)
    }

    fn swap_bundles(installed: &Path, staged: &Path) -> std::io::Result<()> {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let installed = CString::new(installed.as_os_str().as_bytes())?;
        let staged = CString::new(staged.as_os_str().as_bytes())?;
        // SAFETY: both paths remain valid NUL-terminated strings for the syscall.
        if unsafe { libc::renamex_np(installed.as_ptr(), staged.as_ptr(), libc::RENAME_SWAP) } == 0
        {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    fn installed_bundle(executable: &Path) -> Result<PathBuf> {
        let macos = executable
            .parent()
            .context("Missing executable directory")?;
        let contents = macos.parent().context("Missing app Contents")?;
        let bundle = contents.parent().context("Missing app bundle")?;
        if executable.file_name().is_none_or(|name| name != "RushDino")
            || macos.file_name().is_none_or(|name| name != "MacOS")
            || contents.file_name().is_none_or(|name| name != "Contents")
            || bundle.extension().is_none_or(|ext| ext != "app")
        {
            bail!("Automatic updates require an installed RushDino.app, not a development build");
        }
        Ok(bundle.to_path_buf())
    }

    fn validate_bundle(bundle: &Path, version: Option<&str>) -> Result<()> {
        if !fs::symlink_metadata(bundle)?.file_type().is_dir() {
            bail!("App bundle is not a directory");
        }
        let plist = bundle.join("Contents/Info.plist");
        for (key, expected) in [
            ("CFBundleIdentifier", BUNDLE_ID),
            ("CFBundleExecutable", "RushDino"),
        ]
        .into_iter()
        .chain(version.map(|v| ("CFBundleShortVersionString", v)))
        {
            let output = Command::new("/usr/bin/plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist)
                .output()?;
            if !output.status.success()
                || String::from_utf8_lossy(&output.stdout).trim() != expected
            {
                bail!("Invalid app {key}");
            }
        }
        if !bundle.join("Contents/MacOS/RushDino").is_file() {
            bail!("App executable is missing");
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::{
        fs,
        path::Path,
        process::Command,
        thread,
        time::{Duration, Instant},
    };

    fn app(path: &Path, version: &str) {
        let contents = path.join("Contents");
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        fs::create_dir_all(contents.join("Resources")).unwrap();
        fs::copy("/usr/bin/true", contents.join("MacOS/RushDino")).unwrap();
        fs::copy("/usr/bin/true", contents.join("Resources/rushdino")).unwrap();
        let plist = contents.join("Info.plist");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/macos/Info.plist"),
            &plist,
        )
        .unwrap();
        assert!(
            Command::new("/usr/bin/plutil")
                .args(["-replace", "CFBundleShortVersionString", "-string", version])
                .arg(&plist)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(contents.join("Resources/rushdino"))
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(contents.join("MacOS/RushDino"))
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    }

    fn archive(root: &Path) -> tempfile::TempPath {
        let package = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        assert!(
            Command::new("/usr/bin/ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(root)
                .arg(&package)
                .status()
                .unwrap()
                .success()
        );
        package
    }

    #[test]
    fn signed_bundle_rejects_wrong_version_and_rolls_back_when_launch_fails() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("Installed.app");
        let source_dir = tempfile::tempdir().unwrap();
        let replacement = source_dir.path().join("RushDino.app");
        app(&installed, "1.0.0");
        app(&replacement, "2.0.0");
        let exe = installed.join("Contents/MacOS/RushDino");
        let err = super::macos::install_from(
            &exe,
            archive(&replacement),
            "2.0.1",
            Path::new("/usr/bin/false"),
            99_999_999,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("CFBundleShortVersionString"));
        assert!(exe.is_file());
        fs::write(replacement.join("Contents/Resources/rushdino"), b"tampered").unwrap();
        let err = super::macos::install_from(
            &exe,
            archive(&replacement),
            "2.0.0",
            Path::new("/usr/bin/false"),
            99_999_999,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("signature is invalid"));
        assert!(exe.is_file());
        fs::remove_dir_all(&replacement).unwrap();
        app(&replacement, "2.0.0");
        let outcome = super::macos::install_from(
            &exe,
            archive(&replacement),
            "2.0.0",
            Path::new("/usr/bin/false"),
            99_999_999,
        )
        .unwrap();
        assert!(matches!(outcome, InstallOutcome::Restart));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let output = Command::new("/usr/bin/plutil")
                .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
                .arg(installed.join("Contents/Info.plist"))
                .output()
                .unwrap();
            if output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "1.0.0"
            {
                break;
            }
            assert!(Instant::now() < deadline, "previous app was not restored");
            thread::sleep(Duration::from_millis(50));
        }
        assert!(exe.is_file());
        for entry in fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
        {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(".rushdino-update-")
            {
                fs::remove_dir_all(entry.path()).unwrap();
            }
        }
        let outcome = super::macos::install_from(
            &exe,
            archive(&replacement),
            "2.0.0",
            Path::new("/usr/bin/true"),
            99_999_999,
        )
        .unwrap();
        assert!(matches!(outcome, InstallOutcome::Restart));
        let deadline = Instant::now() + Duration::from_secs(10);
        while fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".rushdino-update-")
            })
        {
            assert!(Instant::now() < deadline, "handoff did not clean up");
            thread::sleep(Duration::from_millis(50));
        }
        let output = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
            .arg(installed.join("Contents/Info.plist"))
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "2.0.0");
        assert!(installed.join("Contents/Resources/rushdino").is_file());
    }
}

#[cfg(test)]
mod manual_tests {
    use super::*;

    #[test]
    fn manual_install_returns_the_verified_download_and_keeps_the_app_running() {
        let directory = tempfile::tempdir().unwrap();
        let download = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        std::fs::write(&download, b"verified package").unwrap();
        let outcome = save_verified_download(download, "0.1.4", directory.path()).unwrap();
        let InstallOutcome::Downloaded(path) = outcome else {
            panic!("manual installation must not restart the app");
        };
        assert_eq!(path.parent(), Some(directory.path()));
        assert_eq!(std::fs::read(path).unwrap(), b"verified package");
    }
}
