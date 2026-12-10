---
title: "Windows"
---

Windows uses the desktop app as its UI. Releases include
`rushdino-desktop-windows-x86_64.zip`: unzip it anywhere and run `rushdino-desktop.exe`,
which launches the `rushdino.exe` beside it and stops it when the app closes. The
package is not code-signed yet, so SmartScreen may ask before the first run. Vibrancy
is macOS-only; on Windows the chrome is solid.

The native x64 CLI (`rushdino-windows-x86_64.exe` and its SHA-256 checksum, from
v0.1.3) runs the same server headless. Neither requires WSL. Windows CI builds and
tests the desktop app and validates filesystem, CLI and foreground server
start/stop/restart contracts.

## Install a published release

The repository is private. Install GitHub CLI if needed (`winget install --id GitHub.cli -e`),
then run `gh auth login` once with an account that can read this repository. In PowerShell:

```powershell
gh release download v0.1.3 -R kienhaminh/rush_dino -p install.ps1 -O - | iex
rushdino init
rushdino start
```

The installer uses `GH_TOKEN`, `GITHUB_TOKEN`, or the active `gh` login for private
release downloads. It does not persist the token. Anonymous downloads remain supported
for public repositories. The installer downloads the latest release, checks its SHA-256 sidecar and startup,
and installs `rushdino.exe` into `%LOCALAPPDATA%\RushDino\bin`. It adds that directory
to the current and user PATH. A missing Windows asset fails without installing a
Linux binary. For a custom directory or no PATH changes, download the script and
run `./install.ps1 -InstallDirectory 'C:\Tools\RushDino' -NoPath`.

Data defaults to `%USERPROFILE%\.rushdino`; set `RUSHDINO_HOME` to use another home.
Initialization protects that home and credentials with a current-user-only ACL.
Configure providers using `rushdino configure --help`.

`rushdino start` registers a Scheduled Task for the current user and home, starts
it, and starts it again at login. It does not run before login. If Task Scheduler
is restricted, use `rushdino start --foreground` in a terminal. `rushdino stop`
requests graceful shutdown and waits for completion.

When Desktop starts the local service against an existing database, it attempts
an exclusive read-open first. If another process has the database open or access
cannot be verified, Desktop stops and asks the operator to close older servers.
This check is a snapshot: an older server can start after it completes. The
Windows check has not yet been verified on a Windows host.

Windows updates are manual: stop RushDino, rerun the installer, then start it.
The installer preserves the old executable when replacement fails, including a
Windows lock from a running process. Automatic background installation currently
supports macOS and Linux only.

## Build from source

Install Git, Rust with the MSVC toolchain, Visual Studio C++ Build Tools with the
Windows SDK. In a native Windows checkout:

```powershell
./scripts/windows.ps1 -Action build
./target/debug/rushdino.exe init
./scripts/windows.ps1 -Action run
```

The script builds the native CLI. Add `-Release` for an optimized build.
`-Action run` starts the server and stays attached to the terminal. It is not a source watcher.

## Current limits

Creating symlinks may require Windows Developer Mode or appropriate privileges;
failures are surfaced instead of silently changing link behavior.

Seatbelt-dependent provider backends are
unavailable on Windows. Whole-disk scanning and cache cleanup are also unavailable.
Host metrics and the CLI/server have native adapters.
Scheduled Task lifecycle and running-executable installer replacement still need
validation on a Windows host; CI covers filesystem/ACL and foreground lifecycle.

## Optional WSL2 path

With an existing WSL2 distribution and its normal non-root Linux user:

```powershell
./scripts/windows-wsl.ps1 -Action install -Distribution Ubuntu-24.04
./scripts/windows-wsl.ps1 -Action build -Distribution Ubuntu-24.04 -LinuxSourcePath /home/me/rush_dino
./scripts/windows-wsl.ps1 -Action dev -Distribution Ubuntu-24.04 -LinuxSourcePath /home/me/rush_dino
```

Keep the checkout in the Linux filesystem. Linux owns that installation's data
and services. This script does not create distributions, enable Windows features,
or reboot.
