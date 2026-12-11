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

  Add `--url https://<address desktops reach>:28843` when the machine sits behind NAT or has a domain name, or `--tailscale` to reach it only over your tailnet (no open port).
- **Railway:** deploy the image (`ghcr.io/kienhaminh/rushdino-server:latest`) or this repo (`deploy/railway/Dockerfile`) with a persistent `/data` volume and a generated public domain, plus optional `LITESTREAM_REPLICA_URL`. See [deploy/railway/README.md](deploy/railway/README.md).
- **Docker:** [`deploy/docker/compose.yml`](deploy/docker/compose.yml), or for a quick local test:

  ```bash
  docker build -f deploy/railway/Dockerfile -t rushdino-server:dev .
  docker run -d --name rushdino-dev -p 127.0.0.1:28843:28843 \
    -e RUSHDINO_REMOTE__PUBLIC_URL=https://127.0.0.1:28843 \
    -v rushdino-dev-data:/data rushdino-server:dev
  ```

## Connect RushDino Desktop (one code)

Download the `rushdino-desktop-*` package for your computer from the [desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v) (on macOS, the `.dmg` installs by dragging RushDino to Applications), or run from source (`cd crates/desktop && cargo run`). The macOS and Linux archives carry the `rushdino` server, so the app can also run a local server on a computer with nothing else installed (**This computer › Use local server**).

Install v0.1.4 or newer once to enable desktop updates. In **Settings › General**, the desktop app checks GitHub Releases for a newer stable version for this computer. Choose **Update desktop app** to download it. The check works before you connect to a server.

1. Get a one-time connect code (`rdc1-…`, valid 15 minutes):
   - **VPS:** `install.sh --server` prints one at the end; later, `rushdino connect-code`
   - **Railway:** the `RUSHDINO_SETUP_CODE` variable, or `railway ssh -- rushdino connect-code`
   - **Docker:** `docker exec rushdino-dev rushdino connect-code`
   - **Another computer:** Settings › Devices › Make code on a desktop that is already connected
2. Paste it into Desktop's connect screen and press **Connect**. The code carries the address and, for a server's own certificate, its pin: Desktop trusts that certificate alone for that address and stops if it ever changes. Desktop makes its own Ed25519 key, registers it with the code, and keeps it in your OS keychain (macOS Keychain, Windows Credential Manager, Linux Secret Service); the server's API secret never leaves the server.
3. Over Tailscale, no code at hand? Enter the server URL (or press **Find on tailnet**) and **Pair server**, then approve the 6-character code with `rushdino pair approve <CODE>` or in Settings › Devices on a connected desktop.

Settings › Devices lists every connected desktop; revoke one to stop its key at once. Use saved server profiles in Desktop to switch between local and remote servers.

## Local development (Backend + Desktop)

Run backend (`crates/*`) and GPUI Desktop (`crates/desktop/`, toolchain `1.100.1`) together with dual `cargo-watch` hot-reload:

```bash
./scripts/dev-server-desktop.sh                # backend + desktop hot-reload
./scripts/dev-server-desktop.sh --desktop-only # watch Desktop UI only
./scripts/dev-server-desktop.sh --pair --reset # isolated local pairing test
RUSHDINO_DEV_SERVER_LOGS=1 ./scripts/dev-server-desktop.sh
```

See `scripts/` for local dev watcher/bundle tooling and [docs/windows.md](docs/windows.md) for Windows setup.

## Providers, CLI & updates

- **Providers:** Chat needs a subscription sign-in (OpenAI or Anthropic, in Desktop `Settings › Providers`) or a signed-in coding CLI (Claude Code, Codex, Antigravity, OpenCode). OpenRouter / OpenCode / Vercel AI Gateway add models via API key (`rushdino configure --provider <id> --api-key-stdin`); a running server picks the change up at once.
- **CLI:** Run `rushdino --help` for service and pairing commands (`init`, `start`, `stop`, `restart`, `status`, `pair`, `updates`, `doctor`, `configure`) alongside resource commands (`session`, `agent`, `task`, `memory`, `skill`, `space`, `run`, `process`, `config`).
- **Updates:** Managed CLI installs verify SHA-256 checksums and auto-update when idle (`rushdino updates status|mode|check|apply|retry`).

## Docs & release

Follow [AGENTS.md](AGENTS.md). Preview docs locally with `cd docs && MINTLIFY_TELEMETRY_DISABLED=1 bunx mint@4.3.11 dev --port 3333`.

- [Overview & features](docs/index.md) · [Architecture](docs/architecture.md) · [Operations](docs/features/operations.md)
- [Railway deployment](deploy/railway/README.md) · [Design rules](DESIGN_RULES.md) · [Known gaps](docs/tech-debt.md)
- To publish the next stable desktop patch, run `./scripts/release.sh patch --publish` on a clean, synchronized `dev`. The command opens a release PR into `main`, waits for Linux CI, then builds on your machine and uploads its package under `desktop-vX.Y.Z`. On Apple Silicon it publishes the DMG for installation and the ZIP used by the in-app updater. To retry a merged release or add another supported platform from its native machine, run `./scripts/local-desktop-release.sh vX.Y.Z <merge-commit>`. `--latest` and `--beta` prepare a PR for manual review. Railway has its own [numbered Docker Hub release command](deploy/railway/README.md#7-publish-and-deploy-the-official-docker-hub-image).
- macOS installer from this checkout: `./scripts/build-mac-installer.sh` writes `dist/RushDino-<version>-<arch>.dmg`; set `APPLE_SIGNING_IDENTITY` and `APPLE_NOTARY_PROFILE` to sign and notarize it (otherwise ad-hoc: other Macs open it through Privacy & Security › Open Anyway)

## License

MIT
