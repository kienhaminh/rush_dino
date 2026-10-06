# RushDino

<p align="center">
  <img src="./docs/brand/assets/ready-to-rush.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a local AI workspace. A persistent agent team with one outward identity carries out your work across projects on your own machine, backed by full tracing, quality control and self-improvement from measured results.

## How it runs

- **macOS app** (`macos/`): the native SwiftUI app is where you work with RushDino. It launches the local Rust server, shows the agent's questions and manages Telegram connections.
- **Local server** (`rushdino-server`): serves the API and chat WebSocket. The app starts it on a free loopback port with a secret made for that launch; `rushdino start` runs it headless on port `28847`.
- **Telegram**: an optional chat with your main assistant, in a private chat or in allowed groups. See [docs/telegram.md](./docs/telegram.md).
- **CLI** (`rushdino`): bootstrap, service control and recovery, with Workflow, agent and cron commands for when the app is unavailable.

Runtime data lives in `~/.rushdino` (`config.toml`, `credentials.toml` and the SQLite database). Set `RUSHDINO_HOME` to use another directory.

## Run on macOS

Requires Rust stable and Xcode.

```bash
./scripts/build-and-run.sh
```

Or open `macos/RushDino.xcodeproj` in Xcode and run it; the build bundles `rushdino-server` and `rushdino-supervisor` into the app.

## Run the server headless

Pre-built CLI: Linux x86_64 with glibc 2.39+ (for example, Ubuntu 24.04+). Linux ARM64, including Raspberry Pi, is not yet validated. Native supervised process/script execution currently requires the macOS confinement backend; Linux does not have full execution parity.

Install:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
```

From a source checkout, `./scripts/install.sh` builds and installs the CLI instead. Then:

```bash
rushdino init
rushdino start              # add --foreground to stay attached
```

## CLI

| Command | Purpose |
| --- | --- |
| `rushdino init` | Create the runtime home and config |
| `rushdino start` / `stop` / `restart` / `status` | Control the local server |
| `rushdino health`, `rushdino doctor` | Check the running system |
| `rushdino workflow` | List, inspect, pause, resume, cancel or retry workflows |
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
- Operating guides: [Telegram](./docs/telegram.md), [OpenRouter](./docs/openrouter.md), [dictation](./docs/dictation.md), [metrics and costs](./docs/metrics-costs.md)
- [Learning reviews](./docs/learning-reviews.md) and [known gaps](./docs/tech-debt.md)

## License

MIT
