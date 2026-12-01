---
title: "Operations"
description: "How RushDino is installed, kept running and updated."
---

`rushdino` is one CLI: it initializes a runtime home, starts and stops the server (locally or on a remote Linux host or persistent-volume container such as Railway) and repairs an install, and it embeds the server. The runtime home is `~/.rushdino` by default (`RUSHDINO_HOME` overrides it); secrets live in `credentials.toml`, never in `config.toml`.

<Info>**Status:** Built on macOS and Linux. On Windows, updates are manual and the shell fence is unavailable. An update does not wait for Background processes; see Automatic release updates in [tech debt](../tech-debt.md). Release tags publish CLI/server binaries, a multi-arch server container image, and standalone Desktop packages with SHA-256 checksums. Live Railway Landlock validation remains open; see Docs ahead of code in [tech debt](../tech-debt.md#docs-ahead-of-code).</Info>

## Rules

### Operator access

- **One signed API listener.** The server serves only its API listener, and every operator request is HMAC-signed with the API secret; there is no browser workspace. An old `[web]` section in `config.toml` is ignored on load.
- **Upgrading from retired web access.** An install that ran `rushdino init --web` may still have a Tailscale Serve rule pointing at the retired web port; nothing serves it any more, so the operator removes it once with `tailscale serve --https=443 off` (with `sudo` if Tailscale asks) before running `rushdino init --remote --tailnet` if desired.

Why: one signed API listener avoids a second HTTP listener with separate session credentials; remote operator access goes exclusively through RushDino Desktop over Tailscale (or Telegram).

### Automatic updates

- **Only a managed install updates itself.** The installed service runs a launcher that owns the backend and can replace it. Foreground, development, app-bundle and package-manager binaries never self-install.
- **Modes.** A managed install defaults to automatic stable updates; the operator can choose download-only or off. Pinned and beta versions are manual. Update control is operator-only.
- **Trust is the release host plus SHA-256.** A download is checked against the published checksum and staged before the installation is touched, by the automatic updater and by `rushdino upgrade` and `downgrade` alike. There is no independent publisher signature.
- **Update state is the operator's.** The runtime home's `updates/` folder (settings, markers, staged binaries, receipts and database backups) is closed to agents: their file tools and fenced shells can neither read nor write it. The launcher installs only a binary staged at its own path for that version, never a file a record points to elsewhere.
- **Manual installs stay manual.** `rushdino upgrade --beta`, `--version` and `downgrade` refuse while the managed service runs; they never replace a Homebrew or app-bundle executable. A downgrade does not migrate the database back.
- **An update waits for idle.** It does not proceed while an agent run or a dream is active, and new work cannot be admitted through another adapter while it checks. It never cancels an agent run or a dream. Background processes do not hold an update back: replacing the backend stops them, a gap listed in [tech-debt.md](../tech-debt.md). Forced termination cancels an update rather than authorizing installation.
- **The database and binaries roll back together until activation, and never after.** A candidate is validated before it serves; a failure restores both. Once the new version is active, automatic database rollback is forbidden because admitted work may already have external effects.
- **No guessing.** A failed version is not retried continuously, and an interrupted install pauses the service for repair. Asking to apply while a failure is recorded is refused with the failure, not queued.
- **A failure before installation starts restores service.** When the old backend has stopped but the install journal was never written, the launcher starts the old backend again.
- **Only what can still be used is kept.** Superseded staged binaries and the preflight database copy are removed; the previous binary and the rollback database stay until the next update.
- **An unresponsive backend is replaced, within a budget.** When the budget is exhausted the launcher stays paused for the operator. Health recovery never replays a request or a tool.

Why: a background download must not stop an agent turn, and rolling back an executable alone does not undo a database migration. The service must survive its backend's termination on both supported operating systems.

### Windows

- **Windows x64 runs the desktop app and the same CLI and server.** The desktop package carries its server and launches it like on macOS; its chrome is solid, since vibrancy is macOS-only. The CLI installer verifies the release checksum before replacing the executable in the user's application data, and starts no service.
- **The runtime home and credential files are protected for the current user,** before any secret is written.
- **Service control is a per-user Scheduled Task** started at login, not a machine service.
- **Updates are manual.**
- **What is unavailable fails explicitly.** Provider backends that need the macOS sandbox, whole-disk scanning and cache cleanup refuse to run; nothing launches without its confinement.
- **WSL2 remains an alternative,** with Linux owning its binaries, data and limits.

Why: native installation can ship before a Windows process-confinement backend exists, provided every missing guard refuses instead of running open. Cross-compilation alone does not establish runtime support, so Windows CI checks the startup lifecycle.

### SQLite pool

- **The pool owns the invariant.** A connection returned with a transaction still open is rolled back or closed, never handed to a later caller. Committed writes and ordinary rollbacks are unaffected.

Why: a write cancelled between `BEGIN` and its guard leaves an open transaction with nothing to roll it back, and a later update on that connection would look successful while staying invisible to every other connection. Shielding each store against cancellation was rejected in favour of one rule in the pool.

### Admission quotas

- **Production always starts with the fixed endpoint quotas.** The production executable has no environment variable or argument that relaxes admission.
- **Relaxed, finite quotas exist only in a separate test executable** behind a Cargo feature that ordinary builds do not contain. Tests of admission limits keep the production quotas.
- **Test controls are scoped to one runtime,** never process-wide, and are absent from ordinary builds.

Why: an isolated end-to-end server needs higher limits to run in parallel, but a selector inside the production binary would be one setting away from switching admission off. Separate entry points keep a test build from changing production defaults.

### Development scripts

- **Verification never rewrites or uploads.** Routine checks read generated inputs, and local builds stay local.
- **Destructive or shared effects need a separate, explicit scope:** cleanup, shared-hook installation, additional platform scans and replacing an app bundle. A clean or merged Git state does not establish that a task owns something.
- **Automatic cleanup keeps what can be reused.** It removes only aged build output that nothing can reuse, and keeps anything recent or of unknown ownership. Failed commands keep their evidence.
- **These guards are not a sandbox** or proof of human approval. Procedures live in [docs/engineering/development.md](../engineering/development.md).

Why: agent guidance alone does not prevent a script's side effects, so defaults refuse or preview ambiguous work while explicit maintenance commands stay available. Deleting all build output after each test, or a cache budget by age alone, would trade disk for rebuild churn.

### Remote hosting and pairing

- **Single-operator remote server with persistent storage.** A remote server runs on a Linux VPS (via the CLI and managed service) or inside a container with a persistent volume (such as Railway running Tailscale in userspace-networking mode), keeping its SQLite database, `credentials.toml`, agent workspaces and Tailscale node state on persistent storage.
- **Tailscale is the only remote transport.** The remote API listener is published on HTTPS port 443 solely through Tailscale Serve on the operator's tailnet; `tailscale-funnel-request` is refused on the API listener, with no public internet port or domain required.
- **Desktop-only pairing.** Pairing is initiated and completed exclusively inside the desktop app using a challenge-bound handshake and a short-lived, non-secret verification code approved on the server (`rushdino pair approve <code>`), so no API secret or secret link is ever printed to terminal logs, clipboard, or a browser; the issued credential is written directly to the client's OS keychain.
- **One desktop app for local and remote.** The desktop app supports saved server profiles (remote Tailscale servers and an optional managed local server) without requiring a bundled local server binary for remote-only use.
- **Container confinement is explicit.** Where a container runtime blocks Landlock ABI 3, the server reports the fence as unavailable and applies the documented unfenced safety rules unless the operator turns Sandbox off; in-process file tools retain protected-path blocks on runtime state and credentials.
- **Optional off-host SQLite backup.** Single-operator container deployments keep SQLite on the persistent volume and may replicate backups to S3-compatible object storage (such as a Railway Bucket) instead of requiring a separate database engine.

Why: keeping one SQLite store and private Tailscale transport lets a user move the server off their laptop onto a VPS or Railway without public exposure, a separate database migration, or split desktop distributions.

## Code

| Path | Holds |
| --- | --- |
| `crates/cli/src/main.rs` | The CLI entry point |
| `crates/cli/src/commands` | The CLI commands |
| `crates/cli/src/service` | The managed service on macOS, Linux and Windows |
| `crates/cli/src/updater/` | The managed launcher's updater |
| `crates/common/src/updates.rs` | Downloading and staging a release |
| `crates/server/src/update_maintenance.rs` | Admission control while an update checks for idle |
| `crates/server/src/startup.rs` | Server startup |
| `crates/common/src/db.rs` | Opening and migrating the database |
| `crates/common/migrations` | The schema |
| `scripts` | Development and build scripts |

The schema rules are in [Schema](../schema.md); the development procedures are in [Development](../engineering/development.md).
