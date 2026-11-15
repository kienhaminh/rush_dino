# Local web app

The primary operator surface. From the repository root, `./scripts/build-and-run.sh`
starts the Rust backend and Vite (`http://127.0.0.1:5173`) using `~/.rushdino` by default; see
the root [README](../README.md). On a headless server, `rushdino init --web` serves
the embedded bundle instead ([ADR 0031](../docs/adr/surfaces.md)).

Use the launch link printed by the launcher in each browser that needs access.
Browser sessions are separate between browsers and between `localhost` and
`127.0.0.1`, and between ports. The launch redirect carries a signed session in
its URL fragment; the frontend removes it before routing and persists it in
origin-scoped localStorage. HTTP API calls explicitly send `x-rushdino-session`;
dictation uses a credential WebSocket subprotocol consumed at the web boundary.
Cookies never authenticate. Sessions last 30 days and survive gateway/backend
restarts with the same API secret and browser origin. Rotating the API secret
ends existing sessions. Upgrading from cookie-based sessions requires opening a
new launch link. The new credential version and signing domain invalidate all
legacy cookie tokens, even if replayed as an explicit header or WebSocket
subprotocol with the unchanged API secret. Old cookies may remain in the browser,
but no longer carry authority.
Workspace routes use
`/chat` and `/settings?section=providers`. Old `/#/…` links are upgraded on entry;
both the gateway and embedded web server support direct entry and refresh at workspace paths.

Main chat keeps the conversation and editable draft visible during a connection
interruption. A single inline notice offers reconnection; sending resumes after
the conversation, provider profiles and configuration are reachable again.

## Against an existing backend

The loopback gateway signs `/api/*` requests for an already-running backend, for a
browser that holds its session. It reads only `RUSHDINO_HOME/credentials.toml` (or
`RUSHDINO_API_SECRET`) and never the default home, and refuses to start without a
secret; for a backend the macOS app launched, pass its per-launch secret. Start a
browser session with a launch link from that backend
(`RUSHDINO_HOME=<runtime home> rushdino open --url http://127.0.0.1:<gateway port>`);
the gateway spends it at the backend and returns a signed, expiring session in
the redirect fragment. The API secret never reaches the frontend.

```sh
cd web
bun install --frozen-lockfile
RUSHDINO_HOME=<runtime home> bun run dev     # gateway + Vite
RUSHDINO_HOME=<runtime home> bun run start   # gateway serving web/dist on :3000
```

`RUSHDINO_SERVER_URL` (default `http://127.0.0.1:28847`, loopback HTTP only),
`RUSHDINO_WEB_PORT` (default `3000`) and `RUSHDINO_WEB_VITE_PORT` (default `5173`)
change the endpoints. The managed launcher defaults the gateway to `5183`; Vite
uses the stable `5173` browser origin for its origin-scoped session storage.

## Verification

```sh
bun run lint && bun run format:check && bun run typecheck && bun run build && bun run test
```

`bun run lint` runs `@shadcn/lint` on TSX and Stylelint on CSS. Raw UI colors, off-scale type, radius, motion, shadows and spacing, and consumer restyles are errors across the web app; fixed mascot
artwork is exempt from color checks, and component source may define its own
variants. The command fails on warnings too.
Configure those contracts in `eslint.config.js` and `stylelint.config.mjs`; layout remains screen-owned.

`web/scripts/smoke.py` is the E2E proof: a real Rust server, its database, the
gateway and headless Chrome, with only the LLM transport mocked, in temporary
homes. Build first with `cargo build -p rushdino-server`, then run it bare or
with a scenario flag (`--dev`, `--skills`, `--metrics`, `--steering`,
...; the flags are read in `smoke.py`). It prints the evidence folder holding
assertions, desktop and mobile screenshots and logs.

`python3 -B web/scripts/smoke.py --dev --steering` (from the repository root)
checks Main's same-run steering without a Stop control on desktop and mobile,
including repeated messages, reload, closed-run refusal and suppression of late
replies after API cancellation.
