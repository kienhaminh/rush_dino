---
title: "CLI Reference"
description: "Manage your RushDino server, pairing codes, logs, and updates from the terminal."
---

The `rushdino` CLI manages the background server that powers RushDino Desktop and Telegram channels.

## Common commands

| Command | Description |
| --- | --- |
| `rushdino init` | Initialize `RUSHDINO_HOME` (SQLite database, config, and directories). |
| `rushdino start` | Start the server in the background as a daemon / service. |
| `rushdino start --foreground` | Run the server in the current terminal and stream logs. |
| `rushdino status` | Check whether the server is running and inspect its version and home. |
| `rushdino stop` | Gracefully stop the background server. |
| `rushdino connect-code` | Generate a one-time pairing code to connect a Desktop client. |
| `rushdino configure --help` | View options for configuring providers and server settings. |
| `rushdino sessions export --out chats.jsonl` | Save chats as JSON Lines for evaluation. Narrow it with `--bot <slug>`, `--since 2026-12-01` and `--until 2026-12-15` (days in local time, `--until` included). |

## Environment variables

- `RUSHDINO_HOME` — override the default data directory (`~/.rushdino` on macOS/Linux, `%USERPROFILE%\.rushdino` on Windows).
- `RUSHDINO_PUBLIC_URL` — public HTTPS URL advertised when running behind a reverse proxy or container.

## Updating a server

- **macOS / Linux:** Re-run the install script or update from Desktop when prompted.
- **Windows:** Stop the service with `rushdino stop`, re-run the PowerShell installer, then run `rushdino start`.
- **Docker / Railway:** Pull the latest image tag (`haminhkien98/dinobot:<version>`) and restart the container.
