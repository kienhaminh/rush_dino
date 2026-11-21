---
title: "Install, service and updates"
description: "How RushDino is installed, kept running and updated."
---

- **One CLI.** `rushdino` initializes a runtime home, starts and stops the server, opens the web app and repairs an install. It embeds the server.
- **A managed service.** An installed service runs a launcher that owns the backend, restarts it when it stops responding, and can replace it.
- **Automatic updates.** A managed install downloads stable releases, checks them against the published SHA-256, and installs when no agent run or dream is active. The database and binaries roll back together until the new version is active.
- **Windows.** The same CLI, server and web app run natively on Windows x64 with explicit limits; see [Windows](../windows.md).
- **The runtime home** is `~/.rushdino` by default. Secrets live in `credentials.toml`, never in `config.toml`.

## Status

Built on macOS and Linux. On Windows, updates are manual and the shell fence is unavailable. An update does not wait for Background processes; see Automatic release updates in [tech debt](../tech-debt.md).

## Rules

### Installed services own automatic release updates

- **Only a managed install updates itself.** The installed service runs a launcher that owns the backend and can replace it. Foreground, development, app-bundle and package-manager binaries never self-install.
- **Modes.** A managed install defaults to automatic stable updates; the operator can choose download-only or off. Pinned and beta versions are manual. Update control is operator-only.
- **Trust is the release host plus SHA-256.** A download is checked against the published checksum and staged before the installation is touched. There is no independent publisher signature.
- **An update waits for idle.** It does not proceed while an agent run or a dream is active, and new work cannot be admitted through another adapter while it checks. It never cancels an agent run or a dream. Background processes do not hold an update back: replacing the backend stops them, a gap listed in [tech-debt.md](../tech-debt.md). Forced termination cancels an update rather than authorizing installation.
- **The database and binaries roll back together until activation, and never after.** A candidate is validated before it serves; a failure restores both. Once the new version is active, automatic database rollback is forbidden because admitted work may already have external effects.
- **No guessing.** A failed version is not retried continuously, and an interrupted install pauses the service for repair.
- **An unresponsive backend is replaced, within a budget.** When the budget is exhausted the launcher stays paused for the operator. Health recovery never replays a request or a tool.

Why: a background download must not stop an agent turn, and rolling back an executable alone does not undo a database migration. The service must survive its backend's termination on both supported operating systems.

### Native Windows runtime with explicit limits

- **Windows x64 runs the same CLI, server and embedded web app.** The installer verifies the release checksum before replacing the executable in the user's application data, and starts no service.
- **The runtime home and credential files are protected for the current user,** before any secret is written.
- **Service control is a per-user Scheduled Task** started at login, not a machine service.
- **Updates are manual.**
- **What is unavailable fails explicitly.** Provider backends that need the macOS sandbox, whole-disk scanning and cache cleanup refuse to run; nothing launches without its confinement.
- **WSL2 remains an alternative,** with Linux owning its binaries, data and limits.

Why: native installation can ship before a Windows process-confinement backend exists, provided every missing guard refuses instead of running open. Cross-compilation alone does not establish runtime support, so Windows CI checks the startup lifecycle.

### Pooled SQLite connections never retain a cancelled transaction

- **The pool owns the invariant.** A connection returned with a transaction still open is rolled back or closed, never handed to a later caller. Committed writes and ordinary rollbacks are unaffected.

Why: a write cancelled between `BEGIN` and its guard leaves an open transaction with nothing to roll it back, and a later update on that connection would look successful while staying invisible to every other connection. Shielding each store against cancellation was rejected in favour of one rule in the pool.

### Production quotas are fixed; only a test executable relaxes them

- **Production always starts with the fixed endpoint quotas.** The production executable has no environment variable or argument that relaxes admission.
- **Relaxed, finite quotas exist only in a separate test executable** behind a Cargo feature that ordinary builds do not contain. Tests of admission limits keep the production quotas.
- **Test controls are scoped to one runtime,** never process-wide, and are absent from ordinary builds.

Why: an isolated end-to-end server needs higher limits to run in parallel, but a selector inside the production binary would be one setting away from switching admission off. Separate entry points keep a test build from changing production defaults.

### Development scripts require explicit destructive scope

- **Verification never rewrites or uploads.** Routine checks read generated inputs, and local builds stay local.
- **Destructive or shared effects need a separate, explicit scope:** cleanup, shared-hook installation, additional platform scans and replacing an app bundle. A clean or merged Git state does not establish that a task owns something.
- **Automatic cleanup keeps what can be reused.** It removes only aged build output that nothing can reuse, and keeps anything recent or of unknown ownership. Failed commands keep their evidence.
- **These guards are not a sandbox** or proof of human approval. Procedures live in [docs/engineering/development.md](../engineering/development.md).

Why: agent guidance alone does not prevent a script's side effects, so defaults refuse or preview ambiguous work while explicit maintenance commands stay available. Deleting all build output after each test, or a cache budget by age alone, would trade disk for rebuild churn.

## Where the code starts

| Path | Holds |
| --- | --- |
| `crates/cli/src/main.rs` | The CLI entry point |
| `crates/cli/src/commands` | The CLI commands |
| `crates/cli/src/service` | The managed service on macOS, Linux and Windows |
| `crates/cli/src/updater.rs` | The managed launcher's updater |
| `crates/common/src/updates.rs` | Downloading and staging a release |
| `crates/server/src/update_maintenance.rs` | Admission control while an update checks for idle |
| `crates/server/src/startup.rs` | Server startup |
| `crates/common/src/db.rs` | Opening and migrating the database |
| `crates/common/migrations` | The schema |
| `scripts` | Development and build scripts |

The schema rules are in [Database schema](../schema.md); the development procedures are in [Development](../engineering/development.md).
