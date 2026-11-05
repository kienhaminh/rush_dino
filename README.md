# RushDino

<p align="center">
  <img src="./assets/mascot/full-body.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a local AI workspace. A persistent agent team with one outward identity carries out your work across projects on your own machine, backed by full tracing, quality control and self-improvement from measured results.

## How it runs

- **Web app** (`web/`): the primary development interface, served by the local Rust backend.
- **macOS app** (`macos/`): the optional native SwiftUI client. It launches its own local Rust server and manages Telegram connections.
- **Local server** (`rushdino-server`): serves the API and chat WebSocket. The app starts it on a free loopback port with a secret made for that launch; `rushdino start` runs it headless on port `28847`.
- **Telegram**: an optional chat with your main assistant, in a private chat or in allowed groups. Connect it under Settings → Channels in the web app.
- **CLI** (`rushdino`): bootstrap, service control and recovery, with Workflow, agent and cron commands for when the app is unavailable.

Runtime data lives in `~/.rushdino` (`config.toml`, `credentials.toml` and the SQLite database). `credentials.toml` holds the operator's API secret, which every request to the server is signed with; `rushdino init` or the first server start writes it. Set `RUSHDINO_HOME` to use another directory.

## Run web and backend locally

Requires Rust stable, Python 3 and Bun. Install web dependencies once, then run:

```bash
(cd web && bun install --frozen-lockfile)
./scripts/build-and-run.sh         # Bun/Vite HMR + backend with Rust-only rebuilds
./scripts/dev-watch.sh             # alias for the same development session
./scripts/build-and-run.sh build   # build only
```

Open the one-time launch link it prints (it starts your browser session and lands on
Vite at `http://127.0.0.1:5173`); `rushdino open --url <gateway>` with the same
`RUSHDINO_HOME` makes another. Development defaults to `~/.rushdino`, reusing your
config, provider credentials and database. Stop an existing RushDino service with
`rushdino stop` before starting dev. Set `RUSHDINO_HOME` to use another directory.
Ports and watcher behavior are in [docs/agents/development.md](docs/agents/development.md).

## Optional macOS client

Requires Xcode in addition to Rust and Bun:

```bash
./scripts/build-and-run.sh --macos
./scripts/dev-watch.sh --macos
```

Native modes remain available through `--macos`, for example
`./scripts/build-and-run.sh --macos smoke`. The native implementation lives in
`scripts/build-macos.sh`. Or open `macos/RushDino.xcodeproj` in Xcode.

## Windows

Native Windows x64 builds use `rushdino.exe` with an embedded web workspace.
See the [Windows guide](docs/windows/README.md) for installation, source builds,
Task Scheduler startup, and current feature limits. `scripts/install.ps1` installs
the native release; `scripts/windows.ps1 -Action build` builds it from source.
WSL2 remains optional through `scripts/windows-wsl.ps1`.

## Run the server headless

Pre-built CLI: Linux x86_64 with glibc 2.39+ (for example, Ubuntu 24.04+). Linux ARM64, including Raspberry Pi, is not yet validated. Native supervised process/script execution currently requires the macOS confinement backend; Linux does not have full execution parity.

Install:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
```

From a source checkout, `./scripts/install.sh` builds and installs the CLI instead (with Bun installed it also builds the web UI into the binary). Then:

```bash
rushdino init --web               # needs Tailscale; or --no-web; on a terminal, init asks
rushdino configure --provider anthropic --api-key-stdin < key.txt
rushdino configure --typesafe-key <key> --model-selection auto   # optional: Jev picks each message's model
rushdino start              # add --foreground to stay attached
rushdino open               # open the web workspace with a one-time launch link
```

`rushdino configure` with no arguments asks for a provider and the model selection on a terminal; `--provider ollama --model <name>` needs no key. Runs that name no model use the model picked in Main chat; `auto` lets Jev pick instead and needs a TypeSafe key ([ADR 0032](docs/adr/models.md)). `--web` serves the browser workspace on `127.0.0.1:28848` and publishes it to your tailnet as `https://<machine>.<tailnet>.ts.net/` through `tailscale serve`. It requires [Tailscale](https://tailscale.com/download) installed and connected (`tailscale up`), with MagicDNS and HTTPS certificates enabled for the tailnet; without Tailscale, init refuses to turn the web UI on. A browser gets in only through a one-time launch link: `rushdino open` opens one on this machine, and `rushdino open --tailnet --print` prints one to open on another device. The session lasts 30 days. Restrict who reaches the machine with Tailscale ACLs; Funnel requests are refused ([ADR 0031](docs/adr/surfaces.md), [ADR 0063](docs/adr/runtime-and-safety.md)). On Linux, `rushdino start` installs a systemd user service and enables lingering so it keeps running after you log out.

## Automatic updates on macOS and Linux

Installed CLI services started with `rushdino start` use a managed launcher and
check stable GitHub releases after startup, then roughly every six hours. They
stage the matching executable, verify its SHA-256, and apply it when no work is
active. Releases cover Intel/Apple Silicon macOS and x86_64/ARM64 Linux. macOS
updates the sibling `rushdino-supervisor` helper with the server.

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
bundles do not auto-install. This updates the CLI/server service, not the native
macOS app bundle. Existing foreground services must be restarted once with the
new CLI to adopt the managed launcher.

Validation runs without agent workers and can restore the prior executables and
database if it fails. A failure after normal work is enabled retains backups and
reports an error rather than overwriting new work. If the process or machine dies
during installation, the retained install journal pauses startup for repair;
inspect `rushdino updates status` and the `updates/` backups before restarting.
Downloads trust the project's GitHub release and TLS plus SHA-256 integrity;
publisher signing and notarization are not configured by this mechanism.

## Telegram delivery

The default Bot API transport stops automatic retries when delivery cannot be
confirmed. To recover new outgoing sends automatically without creating a new
Telegram message identity, open **Settings → Channels → Send transport**, select
**MTProto**, and enter your own API ID/API Hash from
[Telegram API development tools](https://my.telegram.org/apps). Save, then use
**Test MTProto connection**. The existing bot token and account pairing still apply.
Secrets and the managed login session stay in `credentials.toml`.

Already bound Bot API messages stay on that transport; changing to MTProto does
not replay old uncertain sends. If you change transports while work is queued,
bound messages pause until their original transport is selected again.

## Telegram groups

Connect each Dino to its own bot token using the existing Telegram settings, add
the bots to one group, and add that group's negative chat ID to **Allowed group
IDs** on each Dino. Each machine must keep its RushDino server running.

For bot-to-bot messages, enable **Bot-to-Bot Communication Mode** for the bots in
BotFather. Address another bot with `/ask@OtherBot` or reply to its message.
RushDino handles addressed bot text through the existing group conversation; it
does not require an `/ask` command registration. For ordinary group discussion,
disable Group Privacy Mode (re-add the bot after changing it), or grant the bot
admin rights. See [Telegram's bot-to-bot settings](https://core.telegram.org/bots/features#bot-to-bot-communication).

Human messages follow the chosen group response mode. Bot messages only trigger
replies when addressed, with at most eight bot-triggered responses per group/topic
until a new accepted human message arrives. Group conversations have no local
tools and cannot read the owner's private Memory or files.

## CLI

Run `rushdino --help` for commands. Service control (`init`, `start`, `stop`, `status`, `open`, `health`, `doctor`, `upgrade`) sits beside one command per object: `session`, `project`, `workflow`, `task`, `agent`, `memory`, `knowledge`, `skill`, `run`, `cron`, `env`, `config` and `kill-switch`, each with actions such as `list`, `get`, `create` and `search`.

Project management includes `project create`, `project update`, `project delete`, `project spec`, `project library`, `project workflow`, and `project conversation`. For example:

```sh
rushdino project list --json
rushdino project folder list --project-id <project-id> --json
rushdino project update <project-id> --isolated true
rushdino project library documents --project <project-id> --json
rushdino project library read --project <project-id> --root <root-id> README.md
rushdino project workflow list <project-id> --json
rushdino project conversation list <project-id> --json
rushdino project spec --help
```

The catalog commands `project list`, `project get --project-id ...` and `project folder ...` return catalog envelopes; `projects get <id> --json` returns the HTTP project detail. Spec revision decisions and retirement are operator-only. Use each command's `--help` for its arguments.

## Development

Follow [AGENTS.md](./AGENTS.md) and [CODING_STANDARDS.md](./CODING_STANDARDS.md). Release with `./scripts/release.sh patch --latest` (stable) or `./scripts/release.sh patch --beta`.

## Docs

Docs keep only what code cannot show: decisions, vision, vocabulary and procedures.

- [Architecture](./ARCHITECTURE.md): boundaries, rules and an index of decisions
- [Architecture decisions](./docs/adr/)
- [Domain terms](./GLOSSARY.md)
- [Design system](./DESIGN.md)
- [Known gaps](./docs/tech-debt.md)

## License

MIT
