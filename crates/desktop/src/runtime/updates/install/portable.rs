//! Handoff for the executable release layouts. The verified download stays owned by
//! the caller until a private, same-directory staging area has been prepared.
use super::{InstallOutcome, manual_download};
use anyhow::{Context, Result, bail};
use std::{
    fs,
    io::Read,
    path::Path,
    process::{Command, Stdio},
};

#[cfg(target_os = "linux")]
const HANDOFF: &str = r#"
app=$1
server=$2
stage=$3
pid=$4
count=0
while kill -0 "$pid" 2>/dev/null; do
  [ "$count" -lt 120 ] || exit 1
  sleep 1
  count=$((count + 1))
done
# Preserve both old files until both new files are installed and launch succeeds.
mv "$app" "$stage/old-app" || exit 1
if ! mv "$server" "$stage/old-server"; then
  mv "$stage/old-app" "$app"
  exit 1
fi
if mv "$stage/new-app" "$app" && mv "$stage/new-server" "$server"; then
  "$app" </dev/null >/dev/null 2>&1 &
  child=$!
  sleep 1
  if kill -0 "$child" 2>/dev/null; then
    rm -rf "$stage"
    exit 0
  fi
fi
rm -f "$app" "$server"
if mv "$stage/old-app" "$app" && mv "$stage/old-server" "$server"; then
  "$app" </dev/null >/dev/null 2>&1 &
fi
"#;

#[cfg(target_os = "windows")]
const HANDOFF: &str = r#"
param([string]$App, [string]$Stage, [int]$ParentId)
$ErrorActionPreference = 'Stop'
try {
  $old = Get-Process -Id $ParentId -ErrorAction SilentlyContinue
  if ($old -and -not $old.WaitForExit(120000)) { exit 1 }
  $backup = Join-Path $Stage 'old.exe'
  Move-Item -LiteralPath $App -Destination $backup
  try {
    Move-Item -LiteralPath (Join-Path $Stage 'new.exe') -Destination $App
    $process = Start-Process -FilePath $App -PassThru
    Start-Sleep -Seconds 1
    $process.Refresh()
    if ($process.HasExited) { throw 'Updated app exited immediately' }
    Remove-Item -LiteralPath $Stage -Recurse -Force -ErrorAction SilentlyContinue
  } catch {
    Remove-Item -LiteralPath $App -Force -ErrorAction SilentlyContinue
    Move-Item -LiteralPath $backup -Destination $App
    Start-Process -FilePath $App
  }
} catch { exit 1 }
"#;

pub(super) fn install(download: tempfile::TempPath, version: &str) -> Result<InstallOutcome> {
    let executable = std::env::current_exe().context("Cannot locate the running app")?;
    if !eligible(&executable) {
        return manual_download(download, version);
    }
    let parent = executable.parent().context("Executable has no directory")?;
    let stage = match tempfile::Builder::new()
        .prefix(".rushdino-update-")
        .tempdir_in(parent)
    {
        Ok(stage) => stage,
        Err(_) => return manual_download(download, version),
    };
    prepare(&download, stage.path())?;
    let mut command = handoff(&executable, stage.path())?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().context("Cannot start update handoff")?;
    let _ = stage.keep();
    Ok(InstallOutcome::Restart)
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}

fn eligible(executable: &Path) -> bool {
    let Some(parent) = executable.parent() else {
        return false;
    };
    if parent.ancestors().any(|dir| dir.join(".git").exists()) || !regular_file(executable) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        executable
            .file_name()
            .is_some_and(|name| name == "RushDino")
            && regular_file(&parent.join("rushdino"))
    }
    #[cfg(target_os = "windows")]
    {
        executable.file_name().is_some_and(|name| {
            name.eq_ignore_ascii_case("RushDino.exe")
                || name.eq_ignore_ascii_case("RushDino-Windows-x64.exe")
                || name.eq_ignore_ascii_case("rushdino-desktop-windows-x86_64.exe")
        }) && is_windows_gui(executable)
    }
}

// The CLI release is named rushdino.exe, indistinguishable by case from
// RushDino.exe on Windows. Release desktop builds use the GUI subsystem.
#[cfg(target_os = "windows")]
fn is_windows_gui(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    fn inspect(path: &Path) -> std::io::Result<bool> {
        let mut file = fs::File::open(path)?;
        let mut dos = [0u8; 64];
        file.read_exact(&mut dos)?;
        if &dos[..2] != b"MZ" {
            return Ok(false);
        }
        let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
        // Reject implausible offsets and avoid seeking through an arbitrary file.
        if !(64..=1_048_576).contains(&offset) {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 94];
        file.read_exact(&mut header)?;
        let optional_magic = u16::from_le_bytes([header[24], header[25]]);
        Ok(&header[..4] == b"PE\0\0"
            && matches!(optional_magic, 0x10b | 0x20b)
            && u16::from_le_bytes([header[92], header[93]]) == 2)
    }
    inspect(path).unwrap_or(false)
}

fn check_magic(path: &Path, magic: &[u8]) -> Result<()> {
    let mut file = fs::File::open(path)?;
    let mut header = vec![0; magic.len()];
    file.read_exact(&mut header)
        .context("Downloaded executable is incomplete")?;
    if header != magic {
        bail!("Downloaded executable has an invalid format");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn prepare(download: &Path, stage: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let listing = Command::new("tar")
        .args(["-tzf"])
        .arg(download)
        .output()
        .context("Cannot inspect update archive")?;
    if !listing.status.success() {
        bail!("Invalid update archive");
    }
    let names = std::str::from_utf8(&listing.stdout).context("Invalid archive filenames")?;
    let mut names: Vec<_> = names.lines().collect();
    names.sort_unstable();
    if names != ["RushDino", "rushdino"] {
        bail!("Update archive has unexpected entries");
    }
    for (name, destination) in [("RushDino", "new-app"), ("rushdino", "new-server")] {
        let output = fs::File::create(stage.join(destination))?;
        let status = Command::new("tar")
            .args(["-xOzf"])
            .arg(download)
            .arg("--")
            .arg(name)
            .stdout(Stdio::from(output))
            .stderr(Stdio::null())
            .status()
            .context("Cannot extract update")?;
        if !status.success() {
            bail!("Cannot extract {name} from update");
        }
        let path = stage.join(destination);
        check_magic(&path, b"\x7fELF")?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn prepare(download: &Path, stage: &Path) -> Result<()> {
    check_magic(download, b"MZ")?;
    fs::copy(download, stage.join("new.exe")).context("Cannot stage update executable")?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn handoff(executable: &Path, stage: &Path) -> Result<Command> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(HANDOFF)
        .arg("rushdino-update")
        .arg(executable)
        .arg(
            executable
                .parent()
                .context("Executable has no directory")?
                .join("rushdino"),
        )
        .arg(stage)
        .arg(std::process::id().to_string());
    Ok(command)
}

#[cfg(target_os = "windows")]
fn handoff(executable: &Path, stage: &Path) -> Result<Command> {
    let script = stage.join("handoff.ps1");
    fs::write(&script, HANDOFF).context("Cannot write update handoff")?;
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .arg("-App")
        .arg(executable)
        .arg("-Stage")
        .arg(stage)
        .arg("-ParentId")
        .arg(std::process::id().to_string());
    Ok(command)
}

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    #[test]
    fn official_desktop_names_are_eligible_but_other_executables_are_not() {
        let dir = tempfile::tempdir().unwrap();
        for (name, subsystem, expected) in [
            ("rushdino-desktop-windows-x86_64.exe", 2, true),
            ("RushDino-Windows-x64.exe", 2, true),
            ("RushDino-Windows-x64.exe", 3, false),
            ("RushDino.exe", 2, true),
            ("rushdino.exe", 3, false),
            ("unrelated.exe", 2, false),
        ] {
            let executable = dir.path().join(name);
            let mut pe = vec![0u8; 128 + 94];
            pe[..2].copy_from_slice(b"MZ");
            pe[60..64].copy_from_slice(&128u32.to_le_bytes());
            pe[128..132].copy_from_slice(b"PE\0\0");
            pe[152..154].copy_from_slice(&0x20bu16.to_le_bytes());
            pe[220..222].copy_from_slice(&(subsystem as u16).to_le_bytes());
            fs::write(&executable, pe).unwrap();
            assert_eq!(eligible(&executable), expected, "{name}");
            fs::remove_file(executable).unwrap();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn handoff_replaces_both_files_or_restores_both_after_failed_launch() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let app = dir.path().join("RushDino");
            let server = dir.path().join("rushdino");
            let stage = dir.path().join("stage");
            fs::create_dir(&stage).unwrap();
            fs::write(&app, "#!/bin/sh\nsleep 2\n# old\n").unwrap();
            fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(&server, "old server").unwrap();
            let new_app = if fail {
                "#!/bin/sh\nexit 1\n"
            } else {
                "#!/bin/sh\nsleep 2\n# new\n"
            };
            fs::write(stage.join("new-app"), new_app).unwrap();
            fs::set_permissions(stage.join("new-app"), fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(stage.join("new-server"), "new server").unwrap();
            fs::write(dir.path().join("unrelated"), "keep").unwrap();
            // A reaped child supplies an already-exited PID without targeting a real app.
            let mut exited = Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
                .unwrap();
            let pid = exited.id();
            exited.wait().unwrap();
            let status = Command::new("/bin/sh")
                .arg("-c")
                .arg(HANDOFF)
                .arg("handoff-test")
                .arg(&app)
                .arg(&server)
                .arg(&stage)
                .arg(pid.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            assert!(fs::read_to_string(&app).unwrap().contains(if fail {
                "# old"
            } else {
                "# new"
            }));
            assert_eq!(
                fs::read_to_string(&server).unwrap(),
                if fail { "old server" } else { "new server" }
            );
            assert_eq!(
                fs::read_to_string(dir.path().join("unrelated")).unwrap(),
                "keep"
            );
            assert_eq!(stage.exists(), fail);
        }
    }
}
