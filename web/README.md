# Local web workspace

The primary operator surface. From the repository root, `./scripts/build-and-run.sh`
starts the Rust backend and Vite (`http://127.0.0.1:5173`) in a disposable home; see
the root [README](../README.md). On a headless server, `rushdino init --web` serves
the embedded bundle instead ([ADR 0031](../docs/adr/0031-server-hosts-the-browser-workspace.md)).

## Against an existing backend

The loopback gateway signs `/api/*` requests for an already-running backend. It
reads only `RUSHDINO_HOME/credentials.toml` (or `RUSHDINO_API_SECRET`) and never
the default home; for a backend the macOS app launched, pass its per-launch secret.

```sh
cd web
bun install --frozen-lockfile
RUSHDINO_HOME=<runtime home> bun run dev     # gateway + Vite
RUSHDINO_HOME=<runtime home> bun run start   # gateway serving web/dist on :3000
```

`RUSHDINO_SERVER_URL` (default `http://127.0.0.1:28847`, loopback HTTP only),
`RUSHDINO_WEB_PORT` (default `3000`) and `RUSHDINO_WEB_VITE_PORT` (default `5173`)
change the endpoints.

## Verification

```sh
bun run lint && bun run format:check && bun run typecheck && bun run build && bun run test
```

`web/scripts/smoke.py` is the E2E proof: a real Rust server, its database, the
gateway and headless Chrome, with only the LLM transport mocked, in temporary
homes. Build first with `cargo build -p rushdino-server`, then run it bare or
with a scenario flag (`--dev`, `--tasks`, `--skills`, `--metrics`, `--studios`,
`--script-workflows`, ...; the flags are read in `smoke.py`). It prints the evidence folder holding
assertions, desktop and mobile screenshots and logs.
