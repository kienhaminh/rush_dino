# RushDino

<p align="center">
  <img src="./assets/mascot/full-body.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a private, single-operator AI agent workspace. You run one `rushdino` server (SQLite state in `~/.rushdino` or `RUSHDINO_HOME`) and connect from **RushDino Desktop** (`crates/desktop/`), locally or remotely over HTTPS (Tailscale optional).

## Self-host (VPS, Railway or Docker)

A remote server opens a **remote port** that lets in only desktops registered with a one-time connect code; each desktop signs every request with its own key, and the operator's API secret works only on the server itself. On a VPS the port serves HTTPS with a certificate the server makes and connect codes pin; on Railway the service's public domain fronts it.

- **Linux VPS:** install, open the remote port (TCP 28843, also in ufw/firewalld when on) and start the service; it prints the address and a connect code:

  ```bash
  curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | sudo bash -s -- --server
  ```

  Desktop requires server API version 3. If the published CLI is older, clone this repository and run `sudo env RUSHDINO_BUILD_FROM_SOURCE=1 ./scripts/install.sh --server` in the checkout. Add `--url https://<address desktops reach>:28843` when the machine sits behind NAT or has a domain name, or `--tailscale` to reach it only over your tailnet (no open port).
- **Railway:** select the prebuilt Docker Hub image `haminhkien98/dinobot:<version>` as the service source, mount a persistent volume at `/data` and generate a public domain. The server release script publishes a numbered image and sets Railway to that tag. See [the Railway deployment guide](deploy/railway/README.md).
- **Docker:** [`deploy/docker/compose.yml`](deploy/docker/compose.yml), or for a quick local test:

  ```bash
  docker build -f deploy/railway/Dockerfile -t rushdino-server:dev .
  docker run -d --name rushdino-dev -p 127.0.0.1:28843:28843 \
    -e RUSHDINO_REMOTE__PUBLIC_URL=https://127.0.0.1:28843 \
    -v rushdino-dev-data:/data rushdino-server:dev
  ```

## Connect RushDino Desktop

On macOS, download **RushDino for Mac** (`RushDino-Mac-Apple-Silicon.dmg` or `RushDino-Mac-Intel.dmg`) and drag **RushDino.app** to Applications. The Mac app contains only the desktop client. You can use a remote server immediately or run one on this Mac. [Desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v)

**Run the server on this Mac.** Local discovery needs a CLI with API version 3 and a runtime home ID. The older v0.1.3 CLI lacks these. To install a compatible CLI from the current source and initialize it:

```bash
git clone https://github.com/kienhaminh/rush_dino.git
cd rush_dino
RUSHDINO_BUILD_FROM_SOURCE=1 ./scripts/install.sh
rushdino init
```

Choose how to run it:

- `rushdino start` runs the server as a background service. Use `rushdino status` to check it and `rushdino stop` to stop it.
- `rushdino start --foreground` prints logs in the terminal. Stop an existing service first. Press Ctrl+C to end the foreground process.

Open Desktop's connection screen. When it detects RushDino on this Mac, choose the local connection to approve it. You can start the CLI while the screen is open. The CLI owns the server's lifetime, so closing the app leaves it running. For a custom port, set `port` in the server’s `config.toml`. If you set the port only in the foreground process’s environment, also supply its loopback `RUSHDINO_URL` when launching Desktop.

Install v0.1.4 or newer once to enable desktop updates. In **Settings › App**, the desktop app checks GitHub Releases for a newer stable version for this computer. Choose **Update desktop app** to download it. The check works before you connect to a server. For a preview build whose updater requires a bundled server, replace RushDino.app once using the client-only DMG. If its background service used the copy inside the old app, install the standalone CLI first. With that CLI on your PATH, run `rushdino stop` before replacing the app, then `rushdino start` to register the standalone CLI with the same runtime home.

**Use a remote server.** The Mac needs only the desktop app.

1. Get a one-time connect code (`rdc1-…`, valid 15 minutes):
   - **VPS:** `install.sh --server` prints one at the end; later, `rushdino connect-code`
   - **Railway:** `railway ssh -- rushdino connect-code`; if the code lacks the public address, add `--url https://<your-generated-domain>.up.railway.app`. See the [Railway guide](deploy/railway/README.md#3-connect-rushdino-desktop) for an unlinked CLI.
   - **Docker:** `docker exec rushdino-dev rushdino connect-code`
   - **Another computer:** Settings › Server › Add a computer on a desktop that is already connected
2. In Desktop, choose **Add server**, paste the code and press **Connect**. The code carries the address and, for a server's own certificate, its pin: Desktop trusts that certificate alone for that address and stops if it ever changes. Desktop makes its own Ed25519 key, registers it with the code, and stores it in an owner-only local file on Mac, Windows Credential Manager on Windows, or Secret Service on Linux; the server's API secret never leaves the server.
3. Over Tailscale, no code at hand? Enter the server URL (or press **Find on tailnet**) and **Pair server**, then approve the 6-character code with `rushdino pair approve <CODE>` or in Settings › Server on a connected desktop.

Settings › Server lists every connected desktop; revoke one to stop its key at once. Use saved server profiles in Desktop to switch between local and remote servers.

## Local development (Backend + Desktop)

Run backend (`crates/*`) and GPUI Desktop (`crates/desktop/`, toolchain `1.100.1`) together with dual `cargo-watch` hot-reload:

```bash
./scripts/dev-server-desktop.sh                # backend + desktop hot-reload
./scripts/dev-server-desktop.sh --desktop-only # watch Desktop UI only
./scripts/dev-server-desktop.sh --pair --reset # isolated local pairing test
RUSHDINO_DEV_SERVER_LOGS=1 ./scripts/dev-server-desktop.sh
```

The older `./scripts/dev-watch.sh --desktop` command still starts both watchers. For Windows setup, see [docs/windows.md](docs/windows.md).

For a disposable test database, run `RUSHDINO_HOME=/path/to/test-home scripts/sanity/inspect.sh runs 10` to inspect recent runs. The script also accepts `messages` and `spans` and opens SQLite read-only.

Run `python3 scripts/deadcode.py --full` for a semantic scan of both Rust workspaces. A completed report exits 1 for findings. Check that both rust-analyzer indexes finished and that no checks were skipped before comparing reports.

Run `python3 scripts/eval.py demo` for five everyday tasks and a paired Dreaming check using a scripted local provider. The [evaluation guide](docs/research/rushdino-evals.md) covers saved comparisons across code, prompts and models.

## Providers, CLI & updates

- **Providers:** Chat needs a subscription sign-in (OpenAI or Anthropic, in Desktop `Settings › Providers`) or a signed-in coding CLI (Claude Code, Codex, Antigravity, OpenCode). OpenRouter / OpenCode / Vercel AI Gateway add models via API key (`rushdino configure --provider <id> --api-key-stdin`); a running server picks the change up at once.
- **OpenAI models.** New connections default to GPT-6.3 Astra (`gpt-6.3-astra`). Automatic selection respects saved choices and account availability. See [model selection](docs/features/models.md) and [how prompts are built](docs/features/context.md).
- **CLI:** Run `rushdino --help` for service and pairing commands (`init`, `start`, `stop`, `restart`, `status`, `pair`, `updates`, `doctor`, `configure`) alongside resource commands (`session`, `agent`, `task`, `memory`, `skill`, `space`, `run`, `process`, `config`).
- **Updates:** Managed CLI installs verify SHA-256 checksums and auto-update when idle (`rushdino updates status|mode|check|apply|retry`).

## Docs & release

Follow [AGENTS.md](AGENTS.md). Preview docs locally with `cd docs && MINTLIFY_TELEMETRY_DISABLED=1 bunx mint@4.3.11 dev --port 3333`.

- [Overview & features](docs/index.md) · [Architecture](docs/architecture.md) · [Operations](docs/features/operations.md)
- [Railway deployment](deploy/railway/README.md) · [Design rules](DESIGN_RULES.md) · [Known gaps](docs/tech-debt.md)
- To publish the next stable desktop patch, run `./scripts/release.sh patch --publish` on a clean, synchronized `dev`. The command opens a release PR into `main`, waits for Linux CI, then builds on your machine and uploads its package under `desktop-vX.Y.Z`. On Apple Silicon it publishes the DMG for installation and the ZIP used by the in-app updater. To retry a merged release or add another supported platform from its native machine, run `./scripts/local-desktop-release.sh vX.Y.Z <merge-commit>`. `--latest` and `--beta` prepare a PR for manual review. Railway has its own [numbered Docker Hub release command](deploy/railway/README.md#7-publish-and-deploy-the-official-docker-hub-image).
- Independent tag-triggered GitHub Actions releases (on commits merged into `main`): pushing `vX.Y.Z` runs [.github/workflows/release-cli.yml](.github/workflows/release-cli.yml) (checks root `Cargo.toml`, builds CLI binaries for `macos-aarch64` and `linux-x86_64`, publishes as Latest, and builds, smoke-tests, and pushes `haminhkien98/dinobot:X.Y.Z` plus `:latest` for stable tags to Docker Hub using `DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN` secrets); pushing `desktop-vX.Y.Z` runs [.github/workflows/release-desktop.yml](.github/workflows/release-desktop.yml) (checks `crates/desktop/Cargo.toml` and `Info.plist`, builds macOS Apple Silicon `.dmg`/`.zip`, publishes with `--latest=false`). Pre-release suffixes (e.g. `-beta.1`) are published as prereleases.
- macOS installer from this checkout: `./scripts/build-mac-installer.sh` writes `dist/RushDino-<version>-<arch>.dmg`; set `APPLE_SIGNING_IDENTITY` and `APPLE_NOTARY_PROFILE` to sign and notarize it (otherwise ad-hoc: other Macs open it through Privacy & Security › Open Anyway)

## License

MIT
