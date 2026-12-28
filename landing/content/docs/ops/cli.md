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
| `rushdino groups list` | List group conversations. |
| `rushdino groups get <id>` | Show a group and its recent messages. |
| `rushdino groups post --group <id> --body <text>` | Post a message to a group (`--body-file`, `-` for stdin, `--request-id`, `--parent-id`, `--silent`). |
| `rushdino groups stop <id>` | Stop pending and running bot turns in a group. |
| `rushdino groups task --group <id> --title <title>` | Create a Board task linked to a group. |
| `rushdino sessions export --out chats.jsonl` | Save chats as JSON Lines for evaluation. Narrow it with `--bot <slug>`, `--since 2026-12-01` and `--until 2026-12-15` (days in local time, `--until` included). |

## Targeting a remote server

Pass `--server <target>` (or set `RUSHDINO_SERVER` / `RUSHDINO_URL`) to run API commands such as `groups`, `tasks`, `runs`, or `health` against a remote server instead of the local daemon:

- **Saved Desktop profile:** pass `active`, the profile name, its id, or its URL. On macOS (and non-macOS dev builds), the CLI reads Desktop's `servers.json` and key file and signs requests with the paired Ed25519 device key (`RD-ED25519`). On Linux/Windows release builds where keys live in the OS keychain, pass `RUSHDINO_DEVICE_KEY`.
- **Headless / CI:** pass an `https://` URL and provide `RUSHDINO_DEVICE_KEY` (`ed25519:<device_id>:<64-hex-seed>`). Remote servers reject the local operator secret (`RUSH_DINO_API_SECRET`).
- Plain `http://` is only accepted for loopback addresses (`localhost`, `127.0.0.1`, `[::1]`). Local-only commands (`init`, `start`, `stop`, `restart`, `status`, `state`, `updates`, `configure`, `doctor --remote`, `reset`, `uninstall`, `upgrade`, `downgrade`) reject `--server`, `RUSHDINO_SERVER`, and `RUSHDINO_URL`.

## Environment variables

- `RUSHDINO_HOME` — override the default data directory (`~/.rushdino` on macOS/Linux, `%USERPROFILE%\.rushdino` on Windows).
- `RUSHDINO_PUBLIC_URL` — public HTTPS URL advertised when running behind a reverse proxy or container.
- `RUSHDINO_SERVER` / `RUSHDINO_URL` — target a saved remote server profile or HTTPS URL.
- `RUSHDINO_DEVICE_KEY` — Ed25519 device credential (`ed25519:<device_id>:<64-hex-seed>`) for headless remote CLI calls.

## Updating a server

- **macOS / Linux service:** Installs new releases by itself (checked every 6 hours), waiting until no bot is working. `rushdino updates mode off|download|auto` changes that; Desktop can also start an update.
- **Windows:** Stop the service with `rushdino stop`, re-run the PowerShell installer, then run `rushdino start`.
- **Railway:** Use the image `haminhkien98/dinobot:latest` with Railway image auto updates on. Each release then deploys by itself, and running turns get up to 100 seconds to finish before the old server stops. To update right away from Desktop (**Update now**), add a Railway project token to the service as `RUSHDINO_DEPLOY_RAILWAY_TOKEN`.
- **Docker:** Run `docker compose pull && docker compose up -d` with `haminhkien98/dinobot:latest`, or pin a numbered tag such as `haminhkien98/dinobot:0.1.7`.
- **A release started by hand** (`rushdino start`, not the service): run `rushdino upgrade`, then restart the server.
- **A build from source:** rebuild it; no release replaces it.

When a newer release is out, Desktop's **Settings › Server** shows **Update now** wherever Desktop can install it: a service, the server inside the app, and a Railway server with a deploy token. A Railway or Docker server without one only shows that the release is out; it runs it once its host deploys the image. A release started by hand offers **Copy command**. Once the server runs the release, the row reads **Up to date**.

## When Desktop is newer than the server

A server tells Desktop the level of what it offers. When it offers less than Desktop reads, Desktop shows none of its data, since some of it would be missing, and covers the whole window with the one way to update that server: **Update server** for a service, **Update now** for a Railway server with a deploy token, the image tag to deploy for Railway or Docker, or the command to run on the host. **Use another server…** switches to a different server meanwhile.
