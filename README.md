<p align="center">
  <img src="./assets/mascot/full-body.png" alt="Pocket Rex, the RushDino mascot" width="160" />
</p>

<h1 align="center">RushDino</h1>

<p align="center">
  <strong>A team of AI agents you run on your own machine or server.</strong>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#remote-setup">Remote setup</a> ·
  <a href="#development">Development</a> ·
  <a href="https://docs.rushdino.app">Docs</a> ·
  <a href="LICENSE">MIT license</a>
</p>

RushDino pairs an open-source desktop app with a server you control. It’s built for one person at a time. You start with **Dino**, a bot that can use your tools and work with your files. Add a teammate to review drafts, for example, and you can give Dino a job like this.

> Read the notes from this week's interviews. Draft a short brief, link each finding to its source, and ask the reviewer to flag anything the notes don't support. Save the draft for me to read.

Dino can hand the draft to the reviewer. You can open it in a **Space** and ask the reviewer directly, “Which finding has the weakest evidence?” The conversation stays with the file.

## How the team works

- **Give each bot a role.** Write its instructions in plain language, choose a model, and decide which tools it can use. Bots can work together or take requests from you directly.
- **Keep the work with your files.** Start in **My Space** or link an existing folder. Each file has its own team chat.
- **Let work continue between chats.** Bots can remember preferences, run recurring tasks, and respond to events while the server is running. You can also reach them through Telegram.
- **Decide when to step in.** Bots choose how to carry out routine work within their permissions. The runtime reviews requests for more access and can ask you to decide in chat.

The server runs tools and keeps conversation history, memory, and configuration on the host you choose. A hosted model or connected service can receive the context it needs for a request. Review [safety & guardrails](https://docs.rushdino.app/ops/safety) before connecting sensitive folders or accounts.

## Quick start

On macOS, install **RushDino Desktop** and choose where to run the server. The Mac app ships separately from the server. For Windows, follow the [Windows guide](https://docs.rushdino.app/install/windows).

### 1. Install Desktop

Choose the disk image for your Mac from [Desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v). The automated build targets Apple Silicon. On Intel, look for a release with an Intel build. Open the `.dmg` and drag **RushDino** into **Applications**.

### 2. Start a server on your Mac

Already hosting RushDino elsewhere? Skip to [connecting a remote server](#connect-desktop).

Install the CLI using the [install script](scripts/install.sh). If the installer updates your shell's `PATH`, open a new terminal before running `rushdino`.

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
```

```bash
rushdino init
rushdino start
rushdino status
```

Open Desktop and select the local server when it appears. Closing Desktop leaves the service running. Use `rushdino stop` to stop it or `rushdino start --foreground` to watch the logs in your terminal.

<details>
<summary>Desktop can't find the local server</summary>

Check `rushdino status` first. This checkout requires server API version 3 and a runtime home ID. If your published CLI is too old, stop the service and build the CLI from the matching checkout with Rust installed.

```bash
git clone https://github.com/kienhaminh/rush_dino.git
cd rush_dino
RUSHDINO_BUILD_FROM_SOURCE=1 ./scripts/install.sh
rushdino init
rushdino start
```

</details>

### 3. Connect a model and try a task

Open **Settings → Providers**. For a local server, choose a signed-in coding CLI such as Codex or Claude Code. For a remote server, you can sign in to ChatGPT or Claude on that server. You can also add an API key for OpenRouter or Vercel AI Gateway. See [models & providers](https://docs.rushdino.app/models/providers) for details.

In **My Space**, choose **+ New → Upload files** and select a short text file. Open the file and try this request in its chat.

> Turn these notes into a checklist. Save it as `checklist.md` in this Space and leave the original untouched.

Open `checklist.md` in **My Space** to review it alongside the original notes.

## Remote setup

Run the server on a host that stays online if you want routines to continue while your laptop is asleep. Choose one deployment method.

### Linux VPS

On a Linux host with systemd, the following command installs the service, opens TCP port `28843` in supported host firewalls, and prints a one-time connect code.

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | sudo bash -s -- --server
```

Allow TCP `28843` from your computer in the cloud firewall. If the server is behind NAT, append `--url https://your-host.example:28843` with the address Desktop can reach. The connect code includes the server's certificate pin.

### Docker Compose or Railway

- **Docker Compose** — From a checkout, follow the [Compose instructions](deploy/docker/compose.yml). Set `RUSHDINO_PUBLIC_URL` to the HTTPS address Desktop can reach. Run `docker compose -f deploy/docker/compose.yml exec rushdino rushdino connect-code` to pair.
- **Railway** — Follow the [deployment guide](deploy/railway/README.md). Mount a persistent volume at `/data`, generate a public domain, and run `railway ssh -- rushdino connect-code` against the service.

### Connect Desktop

In Desktop, choose **Remote server**, paste the one-time code, and select **Connect**. Treat the code as a secret. For another computer, generate a fresh code with `rushdino connect-code` on the server. Then [connect a model](#3-connect-a-model-and-try-a-task).

## Development

RushDino is written in Rust. The [GPUI desktop app](crates/desktop/) talks to the [server](crates/server/), which runs the [agent runtime](crates/agent/). The server stores state in SQLite and files under `RUSHDINO_HOME`.

With Git and rustup installed, clone the repository and start both processes in local pairing mode. The repository [pins the Rust toolchain](rust-toolchain.toml).

```bash
git clone https://github.com/kienhaminh/rush_dino.git
cd rush_dino
cargo install cargo-watch
./scripts/run.sh --pair
```

Follow the pairing instructions printed in the terminal. This mode uses a separate development home and reloads both processes as you edit. To run and reload them independently in separate terminals, start `./scripts/run.sh --server` first and `./scripts/run.sh --desktop` in another terminal. Add `--once` to run without file watchers or `--desktop-only` to watch just the UI.

### Development tools

| Task | Command |
| --- | --- |
| Build the workspace or macOS desktop bundle | `./scripts/build.sh` · `./scripts/build.sh --app` |
| Run server and desktop watchers separately | `./scripts/run.sh --server` · `./scripts/run.sh --desktop` |
| Inspect the last ten runs in a disposable database | `RUSHDINO_HOME=/path/to/test-home scripts/sanity/inspect.sh runs 10` opens SQLite read-only. The script also accepts `messages` and `spans`. |
| Scan both Rust workspaces for unused code | `python3 scripts/deadcode.py --full` exits with status 1 for findings. Check that both indexes finished and no checks were skipped. |
| Preview the landing and docs site locally | `cd landing && bun run dev` |

### Local Rust build cache

Each checkout keeps independent Cargo output directories. Run `scripts/prune-target.sh stale --dry-run` to preview the plan before the open-file check. Run `scripts/prune-target.sh stale` to apply it. Dev launches, successful workspace builds, Rust checks and installed lockfile hooks request cleanup. Each checkout throttles its automatic checks to once an hour.

| Scope | Trigger | Goal | Override |
| --- | ---: | ---: | --- |
| Main checkout, server | 14 GiB | 11.2 GiB | `PRUNE_ROOT_GIB` |
| Main checkout, Desktop | 12 GiB | 9.6 GiB | `PRUNE_DESKTOP_GIB` |
| All linked Git worktrees, server and Desktop combined | 10 GiB | 8 GiB | `PRUNE_WORKTREES_GIB` |

The main checkout checks its own targets and the linked pool. A linked checkout only checks the pool. Within each budget, cleanup selects the oldest eligible units first and removes consumers before dependencies. The limits are soft. A worktree with a busy lease, a locked build, or an open candidate can defer cleanup while idle peers release space. Only superseded workspace builds and invalidated remnants older than three days in native debug and release profiles qualify. The latest completed build per variant, published outputs, dependencies of retained units, third-party crates and unrecognized layouts stay. Disk usage is based on allocated blocks per target and can overestimate physical space shared by APFS clones.

Use `0` to disable an individual budget. Each corresponding `_LOW_GIB` setting (for example `PRUNE_WORKTREES_LOW_GIB`) defaults to 80% of the trigger. Set `PRUNE_STALE_DAYS=0` to disable stale cleanup. Busy automatic checks retry up to ten times at 30-second intervals. See `target/.rushdino-prune-retry.log` or set `PRUNE_RETRY_SECONDS=0` to disable retries.

Running `scripts/prune-target.sh` **without arguments** explicitly invokes `cargo clean --workspace` for the current checkout's root dev and release profiles, including the latest build. Use `scripts/prune-target.sh run cargo test` to protect a custom command through test execution. Plain Cargo commands do not trigger cleanup. The dev, build and check scripts default `SCCACHE_CACHE_SIZE` to `8G` for a new shared daemon and leave an existing daemon running.

### Where to look

| If you're working on… | Start here |
| --- | --- |
| Getting started & core concepts | [Getting Started](https://docs.rushdino.app/start/getting-started) · [Concepts](https://docs.rushdino.app/start/concepts) |
| How bots collaborate and remember | [Bots & Roles](https://docs.rushdino.app/guides/bots) · [Memory](https://docs.rushdino.app/guides/memory) · [Dreaming](https://docs.rushdino.app/guides/dreaming) |
| Files and the desktop experience | [Spaces](https://docs.rushdino.app/guides/spaces) · [Design rules](DESIGN_RULES.md) |
| Server lifecycle, safety, and CLI | [Safety](https://docs.rushdino.app/ops/safety) · [CLI Reference](https://docs.rushdino.app/ops/cli) |

### Releases

GitHub Actions publishes the CLI and Desktop independently. Push a version tag on a commit already merged into `main`. A suffix such as `-beta.1` marks a prerelease.

| Tag | Version check | Published artifacts |
| --- | --- | --- |
| [`vX.Y.Z`](.github/workflows/release-cli.yml) | Workspace version in `Cargo.toml` | CLI binaries for macOS ARM64 and Linux x86-64, plus a smoke-tested `haminhkien98/dinobot:X.Y.Z` image. Stable releases also update GitHub Latest and Docker Hub `latest`. |
| [`desktop-vX.Y.Z`](.github/workflows/release-desktop.yml) | `crates/desktop/Cargo.toml` and `crates/desktop/assets/macos/Info.plist` | Apple Silicon installer (`.dmg`) and updater archive (`.zip`). Desktop releases use `--latest=false`. |

The Docker Hub job needs the repository secrets `DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN`. See the [Railway guide](deploy/railway/README.md#7-publish-and-deploy-the-official-docker-hub-image) to deploy a numbered image.

<details>
<summary>Publish Desktop from a Mac or build a local installer</summary>

From a clean, synchronized `dev`, run `./scripts/release.sh patch --publish` to open a release PR into `main`, wait for checks, merge it, then build and upload the package from this Mac. Use `patch --latest` or `patch --beta` to prepare a PR for manual review instead. To retry after a merge or add another platform from a supported machine, run `./scripts/local-desktop-release.sh vX.Y.Z <merge-commit>`.

For a local installer, `./scripts/build.sh --dmg` writes `dist/RushDino-<version>-<arch>.dmg`. Set `APPLE_SIGNING_IDENTITY` and `APPLE_NOTARY_PROFILE` for signing and notarization. Otherwise the build uses ad hoc signing.

</details>

## Contributing

Bug reports, documentation fixes, and code contributions are welcome. For a bug, include your OS, Desktop and server versions, steps to reproduce, and what you expected. Remove credentials, connect codes, and private conversation content from logs and screenshots.

Before opening a pull request, read [AGENTS.md](AGENTS.md), update the relevant docs in [landing/content/docs/](landing/content/docs/) if user-facing behavior changes, and run `./scripts/check.sh`. It checks formatting, Clippy, repository rules, and affected tests against `origin/dev`. Use `./scripts/check.sh full` for the full suite.

## License

RushDino is available under the [MIT License](LICENSE).
