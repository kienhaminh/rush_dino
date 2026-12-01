# RushDino

<p align="center">
  <img src="./assets/mascot/full-body.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a local place to chat with a team of AI agents. You talk to Main, the team carries out your work on your own machine, and every step is traced; Memory and Dreaming learn from what you say in conversation.

## How it runs

- **Desktop app** (`crates/desktop/`): the native GPUI app and the only UI, released for macOS and Windows. It launches its own local Rust server.
- **Local server** (`rushdino start --foreground`): serves the HTTP API and SSE conversation notifications; dictation uses its own audio WebSocket. The app starts it on a free loopback port with a secret made for that launch; `rushdino start` runs it headless on port `28847`.
- **CLI** (`rushdino`): the one shipped binary, which also runs the server; bootstrap, service control and recovery, with agent commands for when the app is unavailable.

Runtime data lives in `~/.rushdino` (`config.toml`, `credentials.toml` and the SQLite database). `credentials.toml` holds the operator's API secret, which every request to the server is signed with; `rushdino init` or the first server start writes it. Set `RUSHDINO_HOME` to use another directory.

## Run the desktop app and server locally

Requires Rust stable and Python 3. The desktop app is its own Cargo workspace in
`crates/desktop/` (toolchain `1.100.1`); run its Cargo commands from inside that folder.

```bash
./scripts/dev-server-desktop.sh           # server + desktop live dev with cargo-watch
./scripts/dev-watch.sh                    # alias for the same session
./scripts/build-and-run.sh                # build server + desktop, assemble dist/RushDino.app and run it
./scripts/build-and-run.sh build          # build the bundle only
./scripts/build-and-run.sh release        # optimized, ad-hoc signed local bundle
```

Development defaults to `~/.rushdino`, reusing your config, provider credentials and
database. Stop an existing RushDino service with `rushdino stop` before starting dev.
Set `RUSHDINO_HOME` to use another directory. `scripts/sign-and-notarize.sh` signs,
notarizes and staples `dist/RushDino.app`. Watcher behavior is in
[docs/engineering/development.md](docs/engineering/development.md).

## Windows

Windows x64 releases ship the desktop app (`rushdino-desktop-windows-x86_64.zip`, the app with its server beside it) and `rushdino.exe`, the CLI and server alone.
See the [Windows guide](docs/windows.md) for installation, source builds,
Scheduled Task startup, and current feature limits. `scripts/install.ps1` installs
the native release; `scripts/windows.ps1 -Action build` builds it from source.
WSL2 remains optional through `scripts/windows-wsl.ps1`.

## Run the server headless

Pre-built CLI: Linux x86_64 with glibc 2.39+ (for example, Ubuntu 24.04+). Linux ARM64, including Raspberry Pi, is not yet validated. The shell fence uses macOS Seatbelt or Linux Landlock (kernel 6.2+); where neither applies, shell commands ask before running.

Install:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
```

From a source checkout, `./scripts/install.sh` builds and installs the CLI instead. Then:

```bash
rushdino init
rushdino start              # add --foreground to stay attached
```

Then connect a provider: Main runs on an OpenAI connection, and OpenAI and Anthropic connect only by subscription sign-in from the desktop app's Settings › Providers, with no API key and no CLI model setup. OpenRouter, OpenCode and Vercel AI Gateway connect with an API key, there or with `rushdino configure --provider openrouter --api-key-stdin < key.txt`; with no arguments `configure` asks on a terminal. Each bot defaults to Auto for the harness default, without a TypeSafe key or routing call, and exposes Model and Effort controls in the right-hand Bot Info panel for an explicit provider/model and reasoning effort on the next turn; Main picks a tier for delegated work. On Linux, `rushdino start` installs a systemd user service and enables lingering so it keeps running after you log out.

## Automatic updates on macOS and Linux

Installed CLI services started with `rushdino start` use a managed launcher and
check stable GitHub releases after startup, then roughly every six hours. They
stage the matching executable, verify its SHA-256, and apply it when no work is
active. Releases cover Intel/Apple Silicon macOS and x86_64/ARM64 Linux. macOS
replaces the launcher's macOS helper with the server.

```sh
rushdino restart                 # refresh an existing service definition once
rushdino updates status
rushdino updates mode download   # fetch automatically, apply on request
rushdino updates mode auto       # fetch and apply when idle (managed default)
rushdino updates mode off
rushdino updates check           # fetch a newer stable release now
rushdino updates apply           # request installation through the managed server
rushdino updates retry           # retry a recorded failure after correcting it
```

The launcher respects `RUSHDINO_HOME`; settings and receipts live under its
`updates/` directory. Automatic installation supports `/usr/local/bin/rushdino` and
`~/.local/bin/rushdino`; keep that directory writable by the service user.
Source checkouts, debug binaries, Homebrew Cellar/Caskroom installs and `.app`
bundles do not auto-install. This updates the CLI/server service, not the desktop
app bundle. Existing foreground services must be restarted once with the
new CLI to adopt the managed launcher.

Remote web access is gone: if you ran `rushdino init --web` before, remove the
leftover Tailscale rule once with `tailscale serve --https=443 off` (with `sudo`
if Tailscale asks).

Validation runs without agent workers and can restore the prior executables and
database if it fails. A failure after normal work is enabled retains backups and
reports an error rather than overwriting new work. If the process or machine dies
during installation, the retained install journal pauses startup for repair;
inspect `rushdino updates status` and the `updates/` backups before restarting.
`rushdino upgrade` and `rushdino downgrade` download through the same verified
staging; the beta, pinned and downgrade forms refuse while the managed service runs.
Downloads trust the project's GitHub release and TLS plus SHA-256 integrity;
publisher signing and notarization are not configured by this mechanism.

## CLI

Run `rushdino --help` for commands. Service control (`init`, `start`, `stop`, `restart`, `status`, `health`, `capabilities`, `doctor`, `configure`, `updates`, `upgrade`, `downgrade`, `reset`, `uninstall`) sits beside one command per object: `session`, `agent`, `task`, `memory`, `image`, `skill`, `space`, `build`, `run`, `process` and `config`, each with actions such as `list`, `get`, `create` and `search`. Use each command's `--help` for its arguments.

## Development

Follow [AGENTS.md](AGENTS.md) and the [coding standards](docs/coding-standards.md). Release with `./scripts/release.sh patch --latest` (stable) or `./scripts/release.sh patch --beta`.

## Docs

The docs are a [Mintlify](https://mintlify.com) site in [docs/](docs/), read locally. Preview it at `http://localhost:3333`:

```sh
cd docs && MINTLIFY_TELEMETRY_DISABLED=1 bunx mint@4.3.11 dev --port 3333
```

- [Overview and features](docs/index.md)
- [Architecture](docs/architecture.md): boundaries and rules
- [Glossary](docs/glossary.md)
- [Design system](DESIGN.md)
- [Design rules](DESIGN_RULES.md)
- [Known gaps](docs/tech-debt.md)

## License

MIT
