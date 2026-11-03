# Windows

The native x64 CLI includes the Rust server and web workspace. It does not require
WSL. Stable releases from v0.1.3 include `rushdino-windows-x86_64.exe` and its
SHA-256 checksum. Windows CI validates filesystem, CLI and foreground server
start/stop/restart contracts.

## Install a published release

The repository is private. Install GitHub CLI if needed (`winget install --id GitHub.cli -e`),
then run `gh auth login` once with an account that can read this repository. In PowerShell:

```powershell
gh api "repos/kienhaminh/rush_dino/contents/scripts/install.ps1?ref=dev" -H "Accept: application/vnd.github.raw+json" | iex
rushdino init
rushdino start
rushdino open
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
Configure providers using `rushdino configure --help`. `rushdino open` opens the
web workspace with an authenticated launch link.

`rushdino start` registers a Scheduled Task for the current user and home, starts
it, and starts it again at login. It does not run before login. If Task Scheduler
is restricted, use `rushdino start --foreground` in a terminal. `rushdino stop`
requests graceful shutdown and waits for completion.

Windows updates are manual: stop RushDino, rerun the installer, then start it.
The installer preserves the old executable when replacement fails, including a
Windows lock from a running process. Automatic background installation currently
supports macOS and Linux only.

## Build from source

Install Git, Rust with the MSVC toolchain, Visual Studio C++ Build Tools with the
Windows SDK, and Bun. In a native Windows checkout:

```powershell
./scripts/windows.ps1 -Action build
./target/debug/rushdino.exe init
./scripts/windows.ps1 -Action run
```

The script builds the web workspace with the committed lockfile, then the native
CLI. Add `-Release` for an optimized build. `-Action run` serves the built web UI
and stays attached to the terminal. It is not a source watcher.

## Current limits

Native filesystem access rejects reparse points and protected Windows path aliases.
Creating symlinks may require Windows Developer Mode or appropriate privileges;
failures are surfaced instead of silently changing link behavior.

Confined process/script execution and Seatbelt-dependent provider backends are
unavailable on Windows. Whole-disk scanning and cache cleanup are also unavailable.
Host metrics, the CLI/server and embedded web workspace have native adapters.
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
or reboot. WSL retains the Linux limitation: production confined process/script
execution is not yet available there.
