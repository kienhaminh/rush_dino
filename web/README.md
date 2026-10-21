# Local web workspace

From the repository root, `./scripts/build-and-run.sh` (or `./scripts/dev-watch.sh`)
starts the Rust backend plus `bun run dev` in a disposable home. Open
`http://127.0.0.1:5173` for Vite HMR. The managed gateway selects a free loopback
port unless `RUSHDINO_WEB_PORT` is set. Only Rust build inputs trigger backend
rebuilds/restarts; the gateway and Vite stay running, and a failed Rust build
keeps the previous backend available. Ctrl+C stops the session. Use
`./scripts/build-and-run.sh build` for a production build.
The separate gateway/Vite setup below is available for an already-running backend.

On a headless server you do not need this gateway: `rushdino init --web` makes the server serve the bundle it embeds (see the root README and [ADR 0031](../docs/adr/0031-server-hosts-the-browser-workspace.md)). The gateway below is for frontend development and for a backend the desktop app launched.

The web app uses Bun 1.4.2 or newer. Install its dependencies, build the React app, then start the local gateway:

```sh
cd web
bun install --frozen-lockfile
bun run build
RUSHDINO_HOME=/private/tmp/rushdino-web-home bun run start
```

The production gateway serves `web/dist` at `http://127.0.0.1:3000`. Start the RushDino backend separately with the CLI's foreground mode:

```sh
RUSHDINO_HOME=/private/tmp/rushdino-web-home rushdino init
RUSHDINO_HOME=/private/tmp/rushdino-web-home rushdino start --foreground
```

Use the same explicit `RUSHDINO_HOME` when running the gateway if it should read that backend's `credentials.toml`:

```sh
RUSHDINO_HOME=/private/tmp/rushdino-web-home bun run start
```

The gateway reads only `RUSHDINO_HOME/credentials.toml`; it never searches the default home directory. Set `RUSHDINO_HOME` to the actual configured runtime directory only when you intentionally want to use it. `RUSHDINO_API_SECRET` takes precedence over the file. A valid even-length hex value is decoded as bytes; other values are used as UTF-8, matching the CLI. When the backend requires HMAC, the gateway secret must match it. A backend started by the macOS app may use a per-launch secret; use the matching value through `RUSHDINO_API_SECRET`, or start the headless backend with the same explicit runtime home.

For frontend development, the dev script starts both the gateway and Vite:

```sh
RUSHDINO_HOME=/private/tmp/rushdino-web-home bun run dev
```

Vite serves the app at `http://127.0.0.1:5173` and proxies `/api/*` and `/healthz` through the gateway. It opts that exact loopback origin into the gateway's Origin check for the development session.

`RUSHDINO_WEB_PORT` changes the gateway port (default `3000`). `RUSHDINO_SERVER_URL` changes the backend URL (default `http://127.0.0.1:28847`); it must be plain HTTP on `localhost`, `127.0.0.0/8`, or `::1`, with no URL path. The gateway binds only to `127.0.0.1`, accepts same-origin browser writes, limits request bodies to 2 MiB, and does not enable CORS.

OpenRouter is available in Settings → Providers, with browser sign-in or an API-key profile. Sign-in uses a five-minute session owned by the loopback gateway; the callback completes through the runtime, and the browser polls only connection status. The gateway accepts the external redirect only on its exact `http://localhost:<gateway-port>/openrouter/callback` path for an active session. Other API and asset requests retain their Host/Origin protections. Manual catalog sync and New/Free/Stealth discovery metadata are separate from Test connection; selecting a model saves the Main chat choice.

Settings → Coding Agents (`#/settings?section=agents`) displays the CLIs detected on the server machine, their versions, executable paths and local sign-in status from `GET /api/coding-agents`. Refresh repeats detection. Connected means saved sign-in evidence exists; it does not verify a live inference connection.

Settings → Metrics (`#/settings?section=metrics`) reads recorded runtime usage through the existing Metrics, comparison, bottleneck and epoch APIs. Overview, Breakdown, Compare and Bottlenecks share the selected local 24h/7d/30d bucket window; Epochs covers all history. Missing provider measurements remain unavailable instead of zero. Subscription quotas are account-wide and independent of the range. Detailed prompt-cache and bottleneck records can be sparser than retained daily aggregates. The toolbar refreshes the active view; tab and range survive reload through the URL.

Run `bun run test` for the gateway's loopback HTTP integration tests.

## React project structure

```text
src/
  app/                  # Router, Query provider entry and persistent workspace shell
  components/           # Shared composition and official shadcn UI source
  features/
    chat/               # Durable Main runs, transcript, cancellation and Agent questions
    projects/           # Project CRUD and polled overview/activity
    agents/             # Team list, creation, runtime inspection and workspace file editing
    settings/           # Provider profiles, runtime settings and appearance
    metrics/            # Overview, prompt breakdown, cohorts, bottlenecks and epochs
  lib/http.ts           # Typed fetch boundary, API errors and path encoding
  styles.css            # Quiet shell semantic theme and structural layout
server.mjs              # Loopback static server and server-side HMAC gateway
vite.config.ts          # React Fast Refresh and local gateway proxy
```

The UI uses shadcn/ui Nova primitives with Base UI and Tailwind CSS 4. Its Quiet shell palette, system typography and layout follow `docs/design/mock.html`: a 240px sidebar, 36px headers, indigo actions and a 300px inline desktop chat inspector. `components.json` configures the registry and aliases. Add primitives with `bunx --bun shadcn@latest add <component>`. Dialogs, the sidebar, search, chat scrolling and forms use shared primitives. Light, dark and system appearance use the same semantic tokens.

Components use React state for UI concerns and forms. TanStack Query owns server data, request cancellation, polling and invalidation; React Router owns navigation. Each feature defines its own API contracts and operations. HMAC secrets are never bundled into browser code. TypeScript strict checks, React Hooks lint rules, formatting, and a committed Bun lockfile are part of the project.

The gateway is a transport adapter. The Rust runtime continues to own admission, Project PM creation, execution policy, persistence, provider secrets and run cancellation. Do not run the app-managed backend and a second headless backend on the same home at the same time; select one running runtime for the gateway.

The web surface includes Team Activity (`#/team-activity`) alongside Chat, Tasks, Workflows, Projects, Agents and Settings. Team Activity shows persisted sender → recipient exchanges, processing status, failures and direct replies, with agent/status filters and older-message pagination. Its flow counts describe loaded exchanges. Read-only polling every five seconds stops off-route or in a hidden browser tab; viewing a message does not mark it read. Workflow session execution remains in traces and Background work. Chat uses durable HTTP Runs and polling rather than token streaming, and renders Markdown, code blocks and turn actions. Each project opens directly from the sidebar and includes overview, folders, executions and recent activity; there is no standalone Projects list page. The sidebar + creates a project, and deleting one returns to Main chat; “Talk to Dino” opens the shared Main chat. Settings supports creating/editing Ollama and API-key profiles and using already-configured OAuth profiles. New OAuth pairing, explicit API-key removal, Telegram, dictation and native process/window controls remain outside this first version.

## Verification

From `web/`:

```sh
bun install --frozen-lockfile
bun run lint
bun run format:check
bun run build
bun run test
```

The E2E proof starts a real Rust server, its SQLite database, the local web gateway and headless Chrome. Only the LLM transport and bundled asset download endpoint are controlled. It uses temporary runtime homes, never `~/.rushdino`, and cleans up its processes and homes.

```sh
# From the repository root; build using the repository's normal cargo configuration.
cargo build -p rushdino-server
bun run --cwd web build
python3 web/scripts/smoke.py
python3 web/scripts/smoke.py --dev
# Focused server-owned chat picker persistence, independent of other UI flows:
python3 web/scripts/smoke.py --model-choice
# Metrics dashboard, recorded totals, cohorts, range, refresh and reload:
python3 web/scripts/smoke.py --metrics --model-choice
# Composer-width /skill commands, keyboard selection, run context and failed-send retry:
python3 web/scripts/smoke.py --skills
# Studio bridge: approval, storage, forged messages, studio_action, agent.send, state:
python3 web/scripts/smoke.py --studios
```

`--dev` verifies the actual Vite/React development server and its signed proxy. `CHROME` can point to another compatible Chrome executable; the default is `/Applications/Google Chrome.app/Contents/MacOS/Google Chrome`. `RUSHDINO_WEB_SMOKE_BINARY` can select an already-built Rust server. Evidence is written to a fresh `rushdino-web-evidence-*` folder in the system temporary directory; the command prints its full path. It includes assertions, screenshots at 1180×780 and 390×844, and runtime logs. See [QA.md](QA.md) for contract ownership, checks and visual decisions.

`RUSHDINO_WEB_VITE_PORT` changes the development frontend port (default `5173`); both frontend and gateway use strict port selection. The scripts do not modify the operator's default runtime home or provision provider credentials automatically. After starting a fresh backend, add a provider in Settings before using Main.

Main chat reads and saves its provider profile/model choice through the server's `GET/PATCH /api/config` contract (`chat_model_choice`). Web and desktop restore the same persisted choice after restart; browser storage is not used for model selection. Models load from the same server catalog as desktop; selecting a model saves immediately. A failed save restores the confirmed server choice and reports the error. Use profile default stores a null override and sends the profile's current default model explicitly in Manual mode. Removing the chosen provider clears the saved choice.

Development accepts both `localhost` and `127.0.0.1` on the configured Vite port for same-origin proxied requests. Other origins, ports and cross-site requests remain rejected. Check the model-picker flow through the development proxy with `python3 scripts/smoke.py --model-choice --dev --localhost` as well as `--dev` for `127.0.0.1`.

## Host Activity Monitor

The chat inspector displays CPU usage, memory and swap usage in GiB, host uptime, and the last sample time from `GET /api/system/host-metrics`. These values describe the computer running the Rust server. CPU is normalized across logical cores to 0–100%; the first request establishes a baseline and can return no CPU value. Memory usage follows the operating system collector and may differ from Activity Monitor's memory-pressure calculation.

The inspector polls every two seconds while open and the browser tab is visible. A failed refresh retains the last sample, shows Offline, and offers Retry. Unsupported metrics display Unavailable. The endpoint uses the same operator authentication as the other system endpoints; the browser gateway signs its requests.

Tasks (`#/tasks`, `#/tasks/:id`) stores the incoming request, original completion criteria and Project. Start selects a reusable Workflow for one phase; agents generate the nodes for that Task, then route from settled phase results until the original criteria have verified source evidence. Failed phases retain their execution audit and feed their outputs, errors and verifier reports into a separate repair phase, bounded by the original Task limits. A failed phase's outputs cannot complete the Task. The detail view shows phase history, generated nodes and actual results. Task cancellation prevents new phases and propagates to the current execution. Interrupted planning requires an explicit Resume; uncertain child effects must be reconciled through the execution audit before Resume can plan a repair. Executions already consumed by an outcome decision cannot be retried.

Workflows (`#/workflows`) manages versioned phase guidance, instructions, completion criteria and node limits. It has no fixed node list or automation controls. An optional first Workflow can be selected when creating a Task. Existing phases retain their captured version when the catalog is edited.

Execution history (`#/executions`, `#/workflows/:id`) shows persisted execution graphs, directed dependencies and attempt evidence in the mock’s dotted canvas and Workflows/Node/Criteria hub. Final verification is independent of individual node success. Controls use server-advertised actions and version checks; revisions edit objectives and criteria while preserving node contracts, with an advanced JSON editor for graph changes. Templates can be saved and run in their Project or operator scope. Project rows and Workflow links in chat open this view. Desktop Main creates Project-bound Workflows by supplying an explicit `projectId`; the create receipt confirms the persisted binding.

Composer drafts persist text and selected skills together across route changes and reload. Copy to composer copies a previous message into the draft; Send again appends a new turn. Provider View models opens a searchable read-only catalog. Test connection sends a short inference request using the saved profile, credentials and default model; a successful response verifies that model at the time of the test. It can consume provider tokens. The last check badge persists locally across reloads without a new provider call; saving a profile clears its saved check. The catalog-only GET verify API remains compatible with existing clients. Settings saved clears when the form is edited.

The Task browser scenario uses the real server and a local mock provider:

```sh
cargo build -p rushdino-server
python3 web/scripts/smoke.py --tasks
```

It checks request editing and reload, Workflow revision pinning, dynamic agent/node planning, completion evidence, cancellation, and scrollable dialogs with fixed action footers at a short mobile viewport.

The script Workflow browser scenario also drives an adaptive Task through the PM planner and a real script execution:

```sh
# On qualified Apple silicon macOS 26+; run from the repository root.
cargo build -p rushdino-server -p rushdino-supervisor
codesign --force --sign - target/debug/rushdino-supervisor
python3 web/scripts/smoke.py --script-workflows
```

This scenario requires a code-signed `target/debug/rushdino-supervisor` that passes the runtime's host and helper qualification checks. The smoke runner enables the Supervisor only in its disposable runtime home; the server still verifies the helper signature and uses its normal confined execution path. It does not fall back to unsandboxed process execution.
