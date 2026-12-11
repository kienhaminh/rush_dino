---
title: "Operations"
description: "How RushDino is installed, kept running and updated."
---

`rushdino` is one CLI: it initializes a runtime home, starts and stops the server (locally or on a remote Linux host or persistent-volume container such as Railway) and repairs an install, and it embeds the server. The runtime home is `~/.rushdino` by default (`RUSHDINO_HOME` overrides it); secrets live in `credentials.toml`, never in `config.toml`. `rushdino configure` writes those files and then asks a server running on this home to read them again (`POST /api/config/reload`), so a new provider works without a restart.

<Info>**Status:** Built on macOS and Linux. On Windows, updates are manual. Merging a release pull request into `main` publishes CLI/server binaries, a multi-arch server container image, and Desktop packages with SHA-256 checksums; the macOS and Linux Desktop packages carry that release's server, and macOS also gets a disk image that installs by dragging RushDino to Applications (`scripts/build-mac-installer.sh` makes the same from a checkout).</Info>

## Rules

### Operator access

- **One signed API listener.** The server serves only its API listener, and every operator request is HMAC-signed with the API secret; there is no browser workspace. An old `[web]` section in `config.toml` is ignored on load.
- **Upgrading from retired web access.** An install that ran `rushdino init --web` may still have a Tailscale Serve rule pointing at the retired web port; nothing serves it any more, so the operator removes it once with `tailscale serve --https=443 off` (with `sudo` if Tailscale asks) before running `rushdino init --remote --tailnet` if desired.

Why: one signed API listener avoids a second HTTP listener with separate session credentials; remote operator access goes exclusively through RushDino Desktop over Tailscale (or Telegram).

### Automatic updates

- **Only a managed install updates itself.** The installed service runs a launcher that owns the backend and can replace it. Foreground, development, app-bundle and package-manager binaries never self-install.
- **Modes and update surface.** A managed install defaults to automatic stable updates; the operator can choose download-only or off via the CLI or Desktop Settings (`Updates`), and run manual checks or retries over operator-authenticated `/api/version/{status,mode,check,retry}` endpoints. Pinned, beta, and downgraded versions record a persistent hold (`heldVersion`) that pauses automatic upgrades until cleared with `rushdino updates unhold` or a manual stable upgrade.
- **Signed manifest and draft-first release verification.** Release builds publish a consolidated `SHA256SUMS` manifest (signed with Ed25519 into `SHA256SUMS.sig` when `RELEASE_SIGNING_KEY` is configured) into a draft release, verify Windows asset integrity and startup against the draft before promotion, and only then publish the release and Docker image. When pinned verifying keys are configured (or a manifest signature is present), downloads require a valid signature against a trusted key and reject legacy fallback.
- **Update state is the operator's.** The runtime home's `updates/` folder (settings, markers, staged binaries, receipts, crash-budget history, and database backups) is private (`0700` directory, `0600` files) and closed to agents: their file tools and runtime shell checks block reading or writing it. The launcher installs only a binary staged at its own path for that version, never a file a record points to elsewhere.
- **Manual installs stay manual.** `rushdino upgrade --beta`, `--version` and `downgrade` refuse while the managed service runs; they never replace a Homebrew or app-bundle executable. A downgrade does not migrate the database back.
- **Background staging and preflight decoupled from watchdog probes.** Periodic checks, asset downloads, passive readiness checks (`GET /api/version/readiness`), and disposable migration probes (`RUSHDINO_HOME` scoped to the service home) run asynchronously off the watchdog select loop so health probes continue unblocked and shutdown aborts preflight cleanly within two seconds. Before swapping binaries and restarting, the launcher checks child generation and takes an exclusive maintenance lease (`POST /api/version/prepare`); forced termination cancels an update rather than authorizing installation.
- **Conditional release checks.** GitHub release polls persist HTTP `ETag` and `Last-Modified` validators in `updates/releases-cache.json` and reuse cached metadata on `304 Not Modified`.
- **Automatic repair for interrupted validation.** `rushdino updates repair` acquires the updater manager lock, verifies that an interrupted `installing.json` journal stopped during the `validating` phase, restores the backup binary and database, clears the update maintenance lease, records the interrupted validation, and clears the journal; installs interrupted after activation stay manual. Desktop retry requests refuse with `409 Conflict` when repair is needed rather than automating rollback over HTTP.
- **The database and binaries roll back together until activation, and never after.** A candidate is validated before it serves using a configurable startup health timeout (`activationTimeoutSecs` in `updates/settings.json`, defaulting to 90 seconds and clamped to 30–300 seconds); a validation failure restores both. Once the new version is active, automatic database rollback is forbidden because admitted work may already have external effects.
- **No guessing.** A failed version is not retried continuously, and an interrupted install pauses the service for repair. Asking to apply while a failure is recorded is refused with the failure, not queued.
- **A failure before installation starts restores service.** When the old backend has stopped but the install journal was never written, the launcher starts the old backend again.
- **Only what can still be used is kept.** Superseded staged binaries and the preflight database copy are removed; the previous binary and the rollback database stay until the next update.
- **An unresponsive or crashing backend is replaced within a persisted budget.** Both consecutive health-probe failures and non-zero child exits consume a sliding-window restart budget persisted in `updates/crash-budget.json`. When the budget is exhausted (including on launcher restart inside the window), the launcher stays paused for explicit operator intervention rather than respawning in a loop. Health recovery never replays a request or a tool.

Why: a background download must not stop an agent turn, and rolling back an executable alone does not undo a database migration. The service must survive its backend's termination on both supported operating systems.

### Windows

- **Windows x64 runs the desktop app and the same CLI and server.** The desktop package carries its server and launches it like on macOS; its chrome is solid, since vibrancy is macOS-only. The CLI installer verifies the release checksum before replacing the executable in the user's application data, and starts no service.
- **The runtime home and credential files are protected for the current user,** before any secret is written.
- **Service control is a per-user Scheduled Task** started at login, not a machine service.
- **Updates are manual.**
- **What is unavailable fails explicitly.** External sidecars that require macOS Seatbelt confinement (such as the external `codex` sidecar), whole-disk scanning, and cache cleanup refuse to run; nothing launches without its confinement.
- **WSL2 remains an alternative,** with Linux owning its binaries, data and limits.

Why: native installation can ship before a Windows process-confinement backend exists, provided every missing guard refuses instead of running open. Cross-compilation alone does not establish runtime support, so Windows CI checks the startup lifecycle.

### SQLite pool

- **The pool owns the invariant.** A connection returned with a transaction still open is rolled back or closed, never handed to a later caller. Committed writes and ordinary rollbacks are unaffected.
- **Atomic run admission and delivery.** Admitting a user-submitted run checks/inserts the idempotency receipt, inserts the assistant run row, queues the turn onto the conversation lane, and preserves update-maintenance gate rollback within a single SQLite write transaction (`start_run_with_receipt`). SSE conversation updates wake immediately on committed changes via an in-process commit broadcast with a 1,500 ms safety fallback rather than frequent watermark polling.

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
- **These guards are not a sandbox** or proof of human approval.

Why: agent guidance alone does not prevent a script's side effects, so defaults refuse or preview ambiguous work while explicit maintenance commands stay available. Deleting all build output after each test, or a cache budget by age alone, would trade disk for rebuild churn.

### Remote hosting and pairing

- **Single-operator remote server with persistent storage.** A remote server runs on a Linux VPS (via the CLI and managed service) or inside a container with a persistent volume (such as Railway running Tailscale in userspace-networking mode), keeping its SQLite database, `credentials.toml`, agent workspaces and Tailscale node state on persistent storage.
- **Tailscale is the only remote transport.** The remote API listener is published on HTTPS port 443 solely through Tailscale Serve on the operator's tailnet; `tailscale-funnel-request` is refused on the API listener, with no public internet port or domain required.
- **Each desktop has its own key.** A remote server keeps every desktop's Ed25519 public key in `operator_devices`; the desktop signs `RD-ED25519 <device>.<ts>.<nonce>.<sig>` over the same canonical request as the operator HMAC, with the same clock window and replay check. The server never hands out its API secret; the CLI and the local server keep using it. `rushdino devices list|rename|revoke` (and Settings › Devices) manage the list; revoking keeps the row and stops the key at once.
- **One-time connect codes.** `rushdino connect-code` prints `rdc1-…` (the server's tailnet address, or `--url`, plus a random token) that registers one desktop within 15 minutes; a newer code retires unused older ones, and the server stores only the token's SHA-256. A container's `RUSHDINO_SETUP_CODE` (a Railway template fills it with `${{secret()}}`) is accepted once at start and stays used across restarts; `install.sh --server` prints a code at the end. Registering proves the desktop holds the key by signing the token with it.
- **Pairing codes still work.** Without a connect code the desktop starts a challenge-bound pairing with its public key and shows a short, non-secret code approved with `rushdino pair approve <code>` or on a connected desktop; approval registers that key. A desktop that sends no key is told to update. No secret or secret link is printed to terminal logs, clipboard, or a browser.
- **Versions are announced.** `/healthz` reports `service: "rushdino"`, the server name, `api_version` and `min_client_api_version` (both 2 since device keys), so a desktop can refuse a mismatch with a clear message and find servers on the tailnet.
- **One desktop app for local and remote.** The desktop app supports saved server profiles (remote Tailscale servers and an optional managed local server) without requiring a bundled local server binary for remote-only use.
- **One command sets up a Linux server.** `install.sh --server`, run as root, creates a `rushdino` user, keeps the runtime in `/var/lib/rushdino/runtime` (outside that user's home, so the Linux shell guard can split it), runs the server as that user's systemd service with linger, puts an updatable binary in `~rushdino/.local/bin` and a root wrapper at `/usr/local/bin/rushdino`, and with Tailscale runs `init --remote --tailnet`. `rushdino doctor --remote` checks Tailscale, Serve (and that Funnel is off), tailnet HTTPS, linger, clock skew against the HMAC window and the shell guard, and names a fix for each failure. `deploy/docker/compose.yml` runs the server image on a plain Docker host.
- **Runtime guardrails apply uniformly in containers.** Container deployments enforce the same runtime guardrails (protected runtime state and credentials, mission-folder pinning, retrieved-data hygiene, and operator-only HTTP over Tailscale); the Linux shell guard applies where the container runtime exposes Landlock.
- **Containers copy the database aside before migrating.** With `RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1` (set in the server images, which can update themselves) the server writes `data.db.pre-migrate-<unix secs>` with `VACUUM INTO` before applying pending migrations and keeps the newest three.
- **Optional off-host SQLite backup.** Single-operator container deployments keep SQLite on the persistent volume and may replicate backups to S3-compatible object storage (such as a Railway Bucket) instead of requiring a separate database engine.

Why: keeping one SQLite store and private Tailscale transport lets a user move the server off their laptop onto a VPS or Railway without public exposure, a separate database migration, or split desktop distributions.

### Moving state between servers

- The server holds an OS lock for its runtime home throughout startup, migration, worker operation and shutdown. A managed service and a foreground process therefore cannot operate the same home concurrently when both use this protocol. The authenticated configuration response identifies the canonical home so the local Desktop can verify the service before connecting.
- State exports carry follow-up goals, review history and admission receipts. A copy starts with heartbeat disabled. Merging a copy pauses incoming active watches and preserves the destination's heartbeat setting. A hand-over pauses it on the source and restores its previous setting on the destination. Process start and exit journals stay with the machine that owns the processes.

- **One encrypted bundle carries a server's state.** `rushdino state export` (or the desktop) writes a `.rdstate` bundle: a `VACUUM INTO` snapshot of the database, the portable part of `config.toml`, `credentials.toml` (unless `--no-secrets`) and the home folders `agents/`, `skills/`, `documents/`, `work/` and `space-files/`. Its header (version, schema, server name, counts) is readable without the key; everything else is ChaCha20-Poly1305 in 64 KiB frames bound to that header, so a changed, cut or extended bundle is refused. The CLI encrypts with a passphrase (PBKDF2-SHA256, asked on a terminal, at least 12 characters, never an argument or environment variable); the API takes a one-time 32-byte key the desktop makes.
- **Every table has a class.** Each table is carried, carried as a trace (dropped with `--skip-traces`), kept as the server's identity (`operator_devices`, `operator_connect_codes`) or left behind as runtime state; a test fails on a table without a class, and the export and import go by that list.
- **A copy leaves the work with the source; a hand-over moves it.** By default (and always from the CLI) the copy starts with Telegram connections and routines turned off, never carries the server's API secret, and leaves OpenAI and Anthropic sign-ins with the source (their refresh tokens rotate, so two servers cannot share them). An export with `handOver` first pauses the source: Telegram connections, routines and event triggers that are on are turned off and recorded in `state-transfer/hand-over.json`, Dreaming's schedule stops, and the bundle carries them switched on with the sign-ins. `POST /api/state/hand-over` then `complete`s it once the target took the state (the source drops those sign-ins and shows it moved) or `resume`s the work on the source. Coding CLIs keep their own sign-ins on each machine.
- **Linked Spaces move by the operator's choice.** A Space whose folder is outside the runtime home is cloned again from its `origin` remote, copied in the bundle (in a repository: what git tracks or does not ignore, and `.git`), or left out; by default one with a remote is cloned and any other copied. On the target the folder lands in the user's home under a free name and the Space and its mission folders point at it; an undo does not remove it.
- **Import replaces, the target keeps its identity.** `rushdino state import <file> --replace` (or the API) checks the bundle, refuses one from a newer schema, migrates an older one, moves its paths under the target's home, and stages it. Nothing changes while the server runs: it restarts (in place, same process) and applies the staged state at start, before it opens the database. The target keeps its API secret, its desktops and connect codes, and its machine settings (`host`, `port`, `log_level`, paths, `security`, `local_clis`, `coding_agents`, `web`, the browser's binary).
- **Merge adds what the target lacks and keeps the rest.** `rushdino state import <file> --merge` (or `"mode": "merge"` in the API) stages the bundle the same way, and at start brings both databases to the same schema and adds the incoming rows the target lacks; it deletes and overwrites nothing. A row with the same id keeps the target's version (a bot both have keeps the target's settings but gains the source's chats and Memory). Rows that are the same thing under another id are matched by what they are (a Space by its folder, a Telegram chat by its platform ids, a Memory record by its kind, subject, attribute, text and audience, a prompt epoch by its digest) and what points at them follows the target's row; tables numbering their own rows take new numbers, deduplicated by content. A record left pointing at something the target keeps in its own version is left out. Files the target lacks are added and its own copies stay; `config.toml` and `credentials.toml` gain only the keys and whole entries (a profile, a token) the target lacks, never the API secret. Linked Spaces the target already has keep their folders. A merged hand-over runs the source's Telegram connections and routines on the target unless the target has its own. The report lists what was added, what stayed the target's and the settings and secret names filled in.
- **Every apply can be undone.** The replaced database, home folders and settings move to `state-transfer/backups/<time>/` (for a merge: the database and settings from before it, and a log of the files it added, which an undo takes back out), every move is journaled, and a failure (or a stop half-way) puts everything back. The newest three backups are kept; `rushdino state undo` brings the last one back the same way. `rushdino state status` shows what the last apply did.
- **The desktop relays a move between two servers.** Settings › General › **Move data…** picks From and To among the saved servers (this computer's server is started for the move if the app is not using it), what the source does after (**Hand over**, the default, or **Keep running**), Clone, Copy or Leave out for each linked Space (with a warning when a clone would leave uncommitted changes behind), and **Skip traces and logs** and **Leave secrets out**, and whether the target's data is replaced (**Replace**, the default) or kept with what it lacks added (**Merge**). **Replace data on <target>** (or **Merge into <target>**) first checks that both servers pack state the same way and that the target is not on an older schema, then the source packs the bundle with a one-time key that lives only in the desktop's memory, the desktop streams it to a temporary owner-only file and sends it to the target in signed 1 MB pieces (a failed piece is tried again), the target applies it and restarts, and for a hand-over the source completes it. The bundle on the desktop and the export on the source are deleted however the move ends; if it fails during a hand-over, the source runs its work again. The report lists what arrived (for a merge: what was added and what stayed the target's) and which coding CLIs to sign in on the target; after a hand-over away from the server in use the app switches to the target. A server whose work moved shows a *Work moved to <server>* card with **Resume here**.
- Context Hub backup counts include sources, versioned Results, Knowledge revisions, releases and handoff revisions. Staging validates source chunk offsets and SHA-256, Result manifests, Markdown bytes and ZIP digests before replacing the live home. At apply time the server reconciles local source-grant, policy and shared-page withdrawals made since the backup. On a fresh machine, the backup supplies the last known access decisions. [Context Hub](spaces.md#context-hub)
- **Only the operator moves state.** The `/api/state` routes are operator-only, and `state-transfer/` is private runtime state like `updates/`: bots' file tools and shells cannot reach it.

Why: Railway cannot reach a server bound to the Mac's 127.0.0.1, so the state travels as one file the operator carries or the desktop relays, and applying it at start means no running part of the server ever sees half of two states.

## Code

| Path | Holds |
| --- | --- |
| `crates/cli/src/main.rs` | The CLI entry point |
| `crates/cli/src/commands` | The CLI commands |
| `crates/cli/src/service` | The managed service on macOS, Linux and Windows |
| `crates/cli/src/updater/` | The managed launcher's updater |
| `crates/common/src/updates.rs` | Release version checks, channel policy, and downloading and staging a release |
| `crates/server/src/update_maintenance.rs` | Admission control while an update checks for idle (runs, dreams, and background processes) |
| `crates/server/src/startup.rs` | Server startup |
| `crates/server/src/runtime_state.rs` | Atomic `RuntimeSnapshot` for live providers, tools, and prompts |
| `crates/server/src/config_store.rs` | Serialized runtime config and credentials persistence |
| `crates/server/src/workers.rs` | `WorkerSupervisor` managing background workers and timers |
| `crates/server/src/devices.rs` | Registered desktop keys and one-time connect codes |
| `crates/server/src/state_transfer/` | State bundles: format, table classes, export, hand-over, linked Spaces, staging, apply at start and undo |
| `crates/server/src/routes/state.rs` | The `/api/state` export and import routes |
| `crates/security/src/device_auth.rs` | Device-key signatures, registration proofs and connect tokens |
| `crates/common/src/connect_code.rs` | The `rdc1-…` connect code format (the desktop keeps a copy) |
| `crates/common/src/db.rs` | Opening and migrating the database |
| `crates/common/migrations` | The schema |
| `scripts` | Development and build scripts |

Migrations live in `crates/common/migrations/` and dev scripts in `scripts/`.
