---
title: "Windows Guide"
description: "Run RushDino Desktop and the native x64 CLI on Windows."
---

On Windows x64, download `RushDino-Windows-x64.exe` from [Desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v) and run it. SmartScreen may prompt before the first launch. From v0.1.4 onward, **Settings → App** checks for desktop updates automatically.

You can connect Desktop to a [Remote Server](remote.md) or install the native Windows CLI below to run the server locally.

## Install the Windows CLI

The native x64 CLI runs without WSL. Install GitHub CLI if needed (`winget install --id GitHub.cli -e`), then run in PowerShell:

```powershell
gh release download -R kienhaminh/rush_dino -p install.ps1 -O - | iex
rushdino init
rushdino start
```

The installer verifies the release checksum and installs `rushdino.exe` into `%LOCALAPPDATA%\RushDino\bin`, adding it to your user `PATH`. Data defaults to `%USERPROFILE%\.rushdino` (override with `RUSHDINO_HOME`).

- `rushdino start` registers a Scheduled Task for the current user and starts the server at login.
- If Task Scheduler is restricted, run `rushdino start --foreground` in a terminal.
- `rushdino stop` requests a graceful shutdown.

## Updating on Windows

Windows updates are manual: stop the running service, rerun the installer, then start it again:

```powershell
rushdino stop
gh release download -R kienhaminh/rush_dino -p install.ps1 -O - | iex
rushdino start
```

## Notes & current limits

- Creating symlinks may require Windows Developer Mode or elevated privileges.
- Seatbelt-dependent provider sandboxes are macOS-only and unavailable on Windows.
- An optional WSL2 development path is also available via `scripts/windows-wsl.ps1`.
