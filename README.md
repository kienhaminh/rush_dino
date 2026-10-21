# RushDino

<p align="center">
  <img src="./docs/brand/assets/ready-to-rush.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a local AI workspace. A persistent agent team with one outward identity carries out your work across projects on your own machine, backed by full tracing, quality control and self-improvement from measured results.

## How it runs

- **Web app** (`web/`): the primary development interface, served by the local Rust backend.
- **macOS app** (`macos/`): the optional native SwiftUI client. It launches its own local Rust server and manages Telegram connections.
- **Local server** (`rushdino-server`): serves the API and chat WebSocket. The app starts it on a free loopback port with a secret made for that launch; `rushdino start` runs it headless on port `28847`.
- **Telegram**: an optional chat with your main assistant, in a private chat or in allowed groups. See [docs/telegram.md](./docs/telegram.md).
- **CLI** (`rushdino`): bootstrap, service control and recovery, with Workflow, agent and cron commands for when the app is unavailable.

Runtime data lives in `~/.rushdino` (`config.toml`, `credentials.toml` and the SQLite database). Set `RUSHDINO_HOME` to use another directory.

## Run web and backend locally

Requires Rust stable, Python 3 and Bun. Install web dependencies once, then run:

```bash
(cd web && bun install --frozen-lockfile)
./scripts/build-and-run.sh         # Bun/Vite HMR + backend with Rust-only rebuilds
./scripts/dev-watch.sh             # alias for the same development session
./scripts/build-and-run.sh build   # build only
```

Open `http://127.0.0.1:5173`. The backend API uses port `28847`; the internal
development gateway uses a free loopback port. Override these with
`RUSHDINO_WEB_VITE_PORT`, `RUSHDINO_PORT` and `RUSHDINO_WEB_PORT`, respectively.
Web changes use Vite HMR. Only Rust build inputs (under `crates/`, the script
worker and Cargo/toolchain configuration) trigger a backend rebuild/restart.
A failed rebuild keeps the previous backend running; Bun/Vite stays running
through backend restarts. The backend's built-in static web listener is disabled
in development. `build` still produces the production web bundle and Rust binaries.
Each invocation creates and prints a temporary runtime home; the watcher reuses
that home across restarts. To reuse a development home, set `RUSHDINO_HOME`
explicitly. A fresh home has no provider credentials; add a provider in Settings.
Use one server per home. Ctrl+C stops both services and any active build.
For Vite against a separately running backend, see [web development](web/README.md).

## Optional macOS client

Requires Xcode in addition to Rust and Bun:

```bash
./scripts/build-and-run.sh --macos
./scripts/dev-watch.sh --macos
```

Native modes remain available through `--macos`, for example
`./scripts/build-and-run.sh --macos smoke`. The native implementation lives in
`scripts/build-macos.sh`. Or open `macos/RushDino.xcodeproj` in Xcode.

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
```

`rushdino configure` with no arguments asks for a provider and the model selection on a terminal; `--provider ollama --model <name>` needs no key. Runs that name no model use the model picked in Main chat; `auto` lets Jev pick instead and needs a TypeSafe key ([ADR 0032](docs/adr/0032-runs-default-to-the-main-chat-model.md)). `--web` serves the browser workspace on `127.0.0.1:28848` and publishes it to your tailnet as `https://<machine>.<tailnet>.ts.net/` through `tailscale serve`. It requires [Tailscale](https://tailscale.com/download) installed and connected (`tailscale up`), with MagicDNS and HTTPS certificates enabled for the tailnet; without Tailscale, init refuses to turn the web UI on. The workspace has no login of its own, so restrict who reaches the machine with Tailscale ACLs; Funnel requests are refused ([ADR 0031](docs/adr/0031-server-hosts-the-browser-workspace.md)). On Linux, `rushdino start` installs a systemd user service and enables lingering so it keeps running after you log out.

## CLI

| Command | Purpose |
| --- | --- |
| `rushdino init [--web \| --no-web]` | Create the runtime home and config; choose whether to host the web UI on your tailnet |
| `rushdino configure` | Add a provider profile or API keys |
| `rushdino start` / `stop` / `restart` / `status` | Control the local server |
| `rushdino health`, `rushdino doctor` | Check the running system |
| `rushdino workflow` | List, inspect, pause, resume, cancel or retry workflows |
| `rushdino projects` / `skills` / `runs` | Manage projects, install or remove skills, inspect and abort runs |
| `rushdino env` | Run a project branch in its own worktree from `.rushdino/environment.toml` and open it at `http://<id>.<project>.localhost:28849` |
| `rushdino config get` / `set <key> <value>` | Read or change one `config.toml` value on the running server |
| `rushdino kill-switch engage` / `release` / `status` | Halt or resume all autonomous work, even while the server is down |
| `rushdino upgrade [--beta \| --version <v>]` | Upgrade to the latest stable, beta or a pinned release |
| `rushdino downgrade --version <v>` | Install an earlier release |

Run `rushdino --help` for the full list.

## Local web app

The React + TypeScript web app in [`web/`](web/README.md) runs on loopback and uses the same Rust runtime as the desktop app. The initial surface includes Main chat, Projects, Agents and Settings. See [local web setup](web/README.md) for development, production and runtime selection.

## Development

Follow [AGENTS.md](./AGENTS.md) for the required workspace gate, macOS checks, build setup, and Git conventions. Read [CODING_STANDARDS.md](./CODING_STANDARDS.md) before changing source or tests.

Release with `./scripts/release.sh patch --latest` (stable) or `./scripts/release.sh patch --beta`.

## Docs

- [Architecture](./ARCHITECTURE.md)
- [Domain terms](./GLOSSARY.md)
- [Coding standards](./CODING_STANDARDS.md)
- [Architecture decisions](./docs/adr/)
- [Brand and design system](./docs/brand/BRAND.md)
- Operating guides: [Telegram](./docs/telegram.md), [OpenRouter](./docs/openrouter.md), [OpenCode](./docs/opencode.md), [Vercel AI Gateway](./docs/vercel-ai-gateway.md), [dictation](./docs/dictation.md), [metrics and costs](./docs/metrics-costs.md)
- [Known gaps](./docs/tech-debt.md)

## License

MIT
