# RushDino

<p align="center">
  <img src="./docs/brand/assets/ready-to-rush.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a local AI workspace. A persistent agent team with one outward identity carries out your work across projects on your own machine, backed by approval gates, full tracing, quality control and self-improvement from measured results.

## How it runs

- **macOS app** (`macos/`): the native SwiftUI app is where you work with RushDino. It launches the local Rust server, shows approvals and manages Telegram connections.
- **Local server** (`rushdino-server`): serves the API and chat WebSocket. The app starts it on a free loopback port with a secret made for that launch; `rushdino start` runs it headless on port `28847`.
- **Telegram**: an optional chat with your main assistant, in a private chat or in allowed groups. See [docs/telegram.md](./docs/telegram.md).
- **CLI** (`rushdino`): bootstrap, service control and recovery, with Plan, approval, agent and cron commands for when the app is unavailable.

Runtime data lives in `~/.rushdino` (`config.toml`, `credentials.toml` and the SQLite database). Set `RUSHDINO_HOME` to use another directory.

## Run on macOS

Requires Rust stable and Xcode.

```bash
./scripts/build-and-run.sh
```

Or open `macos/RushDino.xcodeproj` in Xcode and run it; the build bundles `rushdino-server` and `rushdino-supervisor` into the app.

## Run the server headless

Pre-built binary for Linux x86_64 (glibc 2.39+, e.g. Ubuntu 24.04+):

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
| `rushdino approvals` | List, approve or deny pending requests |
| `rushdino plan` | List, inspect, pause, resume, cancel or retry plans |
| `rushdino kill-switch engage` / `release` / `status` | Halt or resume all autonomous work, even while the server is down |
| `rushdino upgrade [--beta \| --version <v>]` | Upgrade to the latest stable, beta or a pinned release |
| `rushdino downgrade --version <v>` | Install an earlier release |

Run `rushdino --help` for the full list.

## Development

All three must pass before a change is done:

```bash
cargo check --workspace
cargo clippy --workspace -- -D warnings
cargo test --workspace
```

macOS unit tests: `cd macos && swift test`. Contributor conventions are in [AGENTS.md](./AGENTS.md).

Release with `./scripts/release.sh patch --latest` (stable) or `./scripts/release.sh patch --beta`.

## Docs

- [Architecture](./ARCHITECTURE.md)
- [Domain terms](./CONTEXT.md)
- [Architecture decisions](./docs/adr/)
- [Brand and design system](./docs/brand/BRAND.md)
- [Telegram](./docs/telegram.md)

## License

MIT
