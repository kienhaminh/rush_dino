# Shared OpenUI integration

The `message` tool can propose a panel in local Main and Project conversations.
The backend resolves Project, Task and Workflow bindings from SQLite, captures
an immutable snapshot, generates row actions, and stores the panel with its
assistant message. Web and macOS render the panel inline under the agent's text.
Both use the same offline renderer and authenticated state/action APIs.

Try asking Main to show a Project or Task overview as an interactive panel.
The model can choose from the component grammar in the generated
[prompt](openui-prompt.txt). Unsupported source keeps the server-generated text
summary. See the [wire contract](openui-contract.md) and
[ADR 0034](../adr/0034-shared-openui-panels.md).

## Behavior

- Snapshots contain at most three bindings and 200 rows total; counts describe
  those rows. Remounting preserves the original snapshot.
- A panel mounts its iframe or WKWebView only while its message is near the
  viewport and unmounts when scrolled away, keeping its height; until mounted it
  shows the server text snapshot. A long transcript holds a bounded number of
  renderers.
- Filter, sort and review controls persist across remounting and server restart.
  Web and native share the local operator's state. A stale save returns 409;
  clients reload and disclose the conflict without overwriting the newer state.
- Row actions open existing Projects, Tasks or Workflows only after backend
  admission. They do not mutate work or create a Run. The review checkbox is
  panel state, not task completion.
- Hosts verify the source hash before mounting. The Worker admits a bounded
  literal component grammar before OpenUI evaluates canonical source. The
  renderer has no network access, credentials, arbitrary HTML or model-defined
  actions. Its event bridge checks sender, generation and event sequence.
- Stored transcripts include legacy-readable text blocks and a typed extension;
  unsupported extensions retain their text fallback.

## Repeatable checks

Build the web assets before Rust, then keep `web/dist` stable throughout Rust
compilation and doctests: the server embeds hashed asset filenames.

```sh
cd web
bun install --frozen-lockfile
bun run build
bun run lint
bun run test
cd ..
RUSTC_WRAPPER= cargo check --workspace
RUSTC_WRAPPER= cargo clippy --workspace -- -D warnings
RUSTC_WRAPPER= cargo test --workspace
RUSTC_WRAPPER= cargo build -p rushdino-server
python3 web/scripts/panel-smoke.py
cd macos
swift test --disable-sandbox --disable-automatic-resolution
cd ..
scripts/build-and-run.sh openui-smoke
```

Local socket, AppKit and SwiftPM checks require their normal host permissions;
the Codex filesystem sandbox blocks loopback listeners and SwiftPM's nested
sandbox. `RUSTC_WRAPPER=` is only needed when the local sccache wrapper cannot
start. The native smoke supports `RUSHDINO_OPENUI_SMOKE_ARTIFACT` for its output
and `RUSHDINO_SKIP_RUST=1` when the backend has already been built.

The browser E2E exercises the real Rust agent tool, database, state/actions and
gateway with a local completion fixture. It writes
`dist/openui-integration/browser/results.json` and screenshots. It covers
snapshot counts, inline mounting without a click, state restoration/restart,
invalid-source fallback, a 50-message transcript (bounded mounted iframes while
scrolling end to end, kept height, saved controls after remount, wheel input over
a panel), conflict handling, forged actions, navigation, iframe isolation and
short mobile layouts. The native smoke loads the packaged shared bundle in the
production WKWebView host, verifies state PUT and action POST through a signed
mock API, scrolls 25 inline panels end to end with a bounded number of
WKWebViews and a restored remount, and writes
`dist/openui-integration/native/results.json`. The server integration also writes
`target/tmp/openui_panels.json`, including legacy storage and deleted-target checks.

## Verified results (2026-10-18 KST, inline panels)

- Web typecheck, lint and format check passed; 36 Bun tests passed. The browser
  E2E passed all 12 check groups. In the long-transcript check, 52 messages held
  13 panels; mounted renderers peaked at 4 against a cap of 8 while scrolling.
  The first panel kept its height on unmount (425.5 to 426 px), showed its
  summary, and restored its saved filter on remount. A wheel over a panel moved
  the transcript.
- All 87 Swift tests passed. The native OpenUI smoke passed: 25 inline panels
  held at most 3 WKWebViews against a cap of 6. A remount got a new generation
  and restored the saved filter. The broad native smoke also passed.
- Rust workspace check and Clippy passed. Workspace tests passed apart from one
  agent timeout and three CLI sandbox tests; each passed when rerun alone.

## Verified results (2026-10-17 KST)

- Rust workspace check and Clippy with warnings denied passed. Workspace tests
  passed: 568 tests, zero failures, two intentionally ignored live tests.
- Frozen Bun install, typecheck, production build and lint passed; 20 Bun tests
  passed. The browser E2E passed all 11 check groups, including desktop/mobile
  long-label column visibility. A final narrow mobile check confirmed that the
  Open button remains on one line without horizontal overflow.
- All 86 Swift tests passed. The packaged native OpenUI smoke passed, followed
  by two consecutive repeat runs. A repeat-run crash exposed the smoke window's
  automatic close-time release; the harness now leaves window ownership to Swift.
  The production panel host was not changed for that harness fix.
- The final release backend and Bun gateway were restarted using the disposable
  browser fixture home. Both health endpoints returned 200. Chromium also mounted
  the saved panel through the Rust embedded web listener; served HTML, JavaScript
  and CSS matched the verified build byte-for-byte. Evidence:
  `dist/openui-integration/release-runtime.json` and `release-embedded-panel.png`.

The release benchmark completed with no unhandled mock upstream requests. Results
are in `dist/benchmarks/20261016T152627Z-0228a7a0-dirty/REPORT.md`, compared with
`dist/benchmarks/20261016T143549Z-0228a7a0-dirty/results.json`:

| Metric | Before | After |
| --- | ---: | ---: |
| Cold boot p50 | 175.53 ms | 171.34 ms |
| Warm boot p50 | 57.12 ms | 66.04 ms |
| Idle physical footprint | 18.52 MiB | 19.61 MiB |
| Chat turn p95 | 24.12 ms | 18.94 ms |
| Server binary | 21.89 MiB | 27.69 MiB |

The final binary includes rebuilt web assets. Idle RSS also rose from 24.4 to
37.2 MiB; RSS includes shared/clean pages and is not private memory footprint.
Both measurements ran on a busy development machine, so these snapshots do not
establish a performance regression or improvement. Warm-start and binary growth
remain visible in the evidence; no release performance threshold is claimed.

## Remaining limits

The completion provider is mocked in the E2E; this does not establish layout
reliability across real models. The browser fixture has one status; it checks
filter persistence rather than multi-status filtering. VoiceOver, full physical
focus/copy traversal, native wheel input over a panel, long-transcript
performance measurements and release performance thresholds remain tracked in
[tech debt](../tech-debt.md).

The broader native `scripts/build-and-run.sh smoke` currently fails at
`project coordination: incorrect Activity or extra user chat`, after its auth,
chat, questions and metrics checks. Its assertions were kept intact. The focused
OpenUI smoke passes independently; the broader failure is outside that path.
