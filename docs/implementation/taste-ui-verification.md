# Workspace UI refresh

The existing application uses a consistent neutral and indigo design across Main chat, Projects, Tasks, Workflows, Agents, background work and Settings. Web composes the installed shadcn components; macOS keeps native SwiftUI controls and the existing Brand native palette. No new product pages or backend contracts were added by this presentation pass.

## Changes

- Persistent workspace navigation during route loading, visible page headings, keyboard skip link, bounded mobile sidebar and consistent loading/error/empty states.
- Web semantic brand tokens; native canvas, type scale, focus rings, control radii and status treatments follow [DESIGN.md](../../DESIGN.md).
- Chat reading width and runtime inspector adapt to available space. Native assistant replies sit on the canvas and the compact header leaves more space for work.
- Projects expose clearer summaries and form sections. Tasks use amber for attention, green for completion and stacked lanes below 640px.
- Agents group identity, model/health metadata and actions in cards. Workflow headings and empty states make the objective and next action clearer.
- Command search has an explicit accessible name. Closing Project settings returns keyboard focus to its trigger; transferring into delete confirmation keeps focus in the new dialog.
- Settings groups and responsive tabs preserve access to controls on small screens. Native forms keep close controls and actions outside the scrollable body.
- Shared OpenUI panels use shadcn tables, selects, checkbox, alerts, skeletons and semantic colors, with native palette overrides inside WKWebView. The panel body owns scrolling; host header/footer stay fixed. Snapshot, authentication, persistence and action contracts are unchanged.

The interactive design reference is the [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) canvas on Claude Design.

## Repeatable checks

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
python3 web/scripts/taste-smoke.py --keep-runtime
cd macos
swift test --disable-sandbox --disable-automatic-resolution
cd ..
scripts/build-and-run.sh openui-smoke
```

Build web assets before Rust and keep `web/dist` stable during Rust compilation. The local machine requires `RUSTC_WRAPPER=` when its sccache sandbox cannot start. Browser checks use Python 3.12 with Playwright and Chrome. All manual runtimes use disposable homes.

## Verified results (2026-10-17 KST)

- Frozen Bun install, final production build, TypeScript and full ESLint passed. All 20 Bun tests passed.
- Rust workspace check, Clippy with warnings denied and all 568 tests passed; 2 live tests remain intentionally ignored. After the final web-only focus correction, both embedded-web integration tests passed again.
- All 41 browser check groups passed: 32 route/viewport combinations, navigation/search, compact inspector, short Project and Task forms, keyboard scrolling/themes, controlled failure/retry, populated Agent/Workflow details, OpenUI state/action and runtime health. Project dismissal/save/delete-transfer focus checks passed. No page errors, unexpected console errors or unexpected HTTP failures.
- The full existing panel regression passed all 11 groups, including malformed-source fallback, backend restart persistence, two-client conflicts, forged actions and long-label mobile rows.
- All 86 Swift tests passed, plus native page captures, window chrome and packaged WKWebView smoke. The optimized Swift/Rust builds also passed as additional checks; the retained local app uses current debug binaries.
- Independent read-only review found no actionable defects in the UI and focused accessibility changes.

The local macOS preview was rebuilt and launched from `dist/taste-ui/native/app/RushDino.app`; its isolated backend returned HTTP 200 and remains running. See `dist/taste-ui/native/launch-health.json` for process/runtime details.

The retained web preview is `http://127.0.0.1:53521/#/agents`; its runtime metadata lives in `dist/taste-ui/final/results.json`.

## Evidence

- `dist/taste-ui/final/results.json` and adjacent screenshots: final real-runtime UI checks.
- `dist/taste-ui/panel-regression/results.json`: full OpenUI behavior regression on the refreshed renderer.
- `dist/taste-ui/workspace-checks.json`: workspace build/test outcomes.
- `dist/taste-ui/baseline`: 24 web captures before this refresh.
- `dist/taste-ui/native/before` and `after`: 168 baseline and 172 updated native captures, including light/dark page states and dialogs.
- `dist/taste-ui/native/openui/results.json`: packaged WKWebView initialization, saved controls and admitted action.
- `dist/taste-ui/native/window-chrome`: window behavior and search/draft preservation.

## Limits

The broad native smoke now passes in the packaged app. Follow-up verification corrected its stale Project coordination and Experiments expectations against ADRs 0026 and 0027, retaining provenance, isolation, receipt and token-reduction assertions. See [Workflow inspector and smoke follow-up](workflow-inspector-verification.md). Browser fixtures use a mock completion provider; retained previews support saved data and controls, while new chat completion requires a running provider. Physical VoiceOver traversal and a new release-performance benchmark are not part of this presentation-only check.

Code inspection also identified a pre-existing native-panel limitation: appearance is passed when mounting the document, so a live system-theme switch while the sheet stays open may require reopening. Static light/dark appearance passed; that live transition remains tracked in tech debt.
