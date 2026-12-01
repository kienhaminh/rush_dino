# RushDino

<p align="center">
  <img src="./assets/mascot/full-body.png" alt="Pocket Rex, the RushDino mascot" width="280" />
</p>

RushDino is a private, single-operator AI agent workspace. You run one `rushdino` server (SQLite state in `~/.rushdino` or `RUSHDINO_HOME`) and connect from **RushDino Desktop** (`crates/desktop/`), locally or remotely over Tailscale.

## Self-host privately (VPS or Railway over Tailscale)

- **Linux VPS:** Install the CLI, publish the API privately on Tailscale HTTPS 443 (`tailscale-funnel-request` refused), and start the systemd user service:

  ```bash
  curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
  rushdino init --remote --tailnet
  rushdino start
  ```

- **Railway / Docker:** Deploy from this repo (`deploy/railway/Dockerfile`) or the prebuilt multi-arch image (`ghcr.io/kienhaminh/rushdino-server:latest`) with a persistent `/data` volume, `TS_AUTHKEY`, and optional `LITESTREAM_REPLICA_URL`. See [deploy/railway/README.md](deploy/railway/README.md).
- **Local Docker test (no Tailscale):**

  ```bash
  docker build -f deploy/railway/Dockerfile -t rushdino-server:dev .
  docker run -d --name rushdino-dev -p 127.0.0.1:28847:28847 \
    -e TAILSCALE_ENABLED=false -e RUSHDINO_HOST=0.0.0.0 \
    -v rushdino-dev-data:/data rushdino-server:dev
  ```

## Connect RushDino Desktop (zero-secret pairing)

Download the standalone `rushdino-desktop-*` archive (+ `.sha256`) from GitHub Releases, or run from source (`cd crates/desktop && cargo run`).

1. Enter your server URL (`https://<host>.<tailnet>.ts.net` or `http://127.0.0.1:28847`). Desktop displays a short 6-character code (`XXX-XXX`).
2. Approve the request on the server (no API secret is ever printed):
   - **VPS:** `rushdino pair approve <CODE>`
   - **Railway:** `railway ssh -- rushdino pair approve <CODE>`
   - **Local Docker:** `docker exec rushdino-dev rushdino pair approve <CODE>`
3. Desktop receives the operator HMAC secret over the challenge-bound handshake and stores it directly in your OS Keychain (macOS Keychain, Windows Credential Manager, Linux Secret Service). Use saved server profiles in Desktop to switch between local and remote servers.

## Local development (Backend + Desktop)

Run backend (`crates/*`, `spaces/`) and GPUI Desktop (`crates/desktop/`, toolchain `1.100.1`) together with dual `cargo-watch` hot-reload:

```bash
./scripts/dev-server-desktop.sh                # backend + desktop hot-reload
./scripts/dev-server-desktop.sh --desktop-only # watch Desktop UI only
./scripts/dev-server-desktop.sh --pair --reset # isolated local pairing test
RUSHDINO_DEV_SERVER_LOGS=1 ./scripts/dev-server-desktop.sh
```

See [docs/engineering/development.md](docs/engineering/development.md) and [docs/windows.md](docs/windows.md) for local bundles, watcher details, and Windows setup.

## Providers, CLI & updates

- **Providers:** Connect OpenAI or Anthropic via Desktop `Settings › Providers` (subscription sign-in), or OpenRouter / OpenCode / Vercel AI Gateway via API key (`rushdino configure --provider <id> --api-key-stdin`).
- **CLI:** Run `rushdino --help` for service and pairing commands (`init`, `start`, `stop`, `restart`, `status`, `pair`, `updates`, `doctor`, `configure`) alongside resource commands (`session`, `agent`, `task`, `memory`, `skill`, `space`, `run`, `process`, `config`).
- **Updates:** Managed CLI installs verify SHA-256 checksums and auto-update when idle (`rushdino updates status|mode|check|apply|retry`).

## Docs & release

Follow [AGENTS.md](AGENTS.md) and [docs/coding-standards.md](docs/coding-standards.md). Preview docs locally with `cd docs && MINTLIFY_TELEMETRY_DISABLED=1 bunx mint@4.3.11 dev --port 3333`.

- [Overview & features](docs/index.md) · [Architecture](docs/architecture.md) · [Operations](docs/features/operations.md)
- [Railway deployment](deploy/railway/README.md) · [Design rules](DESIGN_RULES.md) · [Known gaps](docs/tech-debt.md)
- Release tags (`v*`): `./scripts/release.sh patch --latest` (or `--beta`)

## License

MIT
