# Workflow inspector and smoke follow-up

## Outcome

The floating Workflow details inspector now has a separate title/control bar and full-width Executions, Node and Criteria tabs. The shared shadcn Tabs connects each tab to its panel and activates keyboard navigation. One shared ScrollArea contains the content. Node names can wrap, status appears once, and attempt/time-limit/duration metadata is separate from the assignee and instructions. Input/output rows are compact, with history below. Existing graph selection, dependency navigation, move/reset and collapse behavior are preserved; the bottom-right resize handle was subsequently removed at the user’s request. The design prototype reflects these states and interactions.

## Native smoke corrections

- **Project coordination:** ADR 0026 deliberately records the coordinator plus a child Main synthesis, including when a request is stopped. The smoke now checks source/parent/conversation provenance, exactly one Main result receipt, isolation from another Project, no extra user conversation or Workflow, terminal settlement and successful deletion. It no longer rejects the intended second activity.
- **Experiments:** ADR 0027 uses lazy skill discovery in live Main, whose static skill index is empty. Frozen Trial Variants still have explicit skill indexes. The smoke checks the exact saved subsets and compares the lean Variant to the unchanged Variant, requiring a smaller index and an exact matching API delta. The observed removal reduced the index by 62 tokens.

No production backend contract was changed to accommodate either check.

## Evidence

- `dist/project-coordination/diagnosis.json`: original failures and run/Variant evidence.
- `dist/project-coordination/full-smoke.log` and `full-smoke.exit-code`: complete packaged native smoke, exit 0.
- `dist/project-coordination/smoke-project-coordination.json`: linked runs, one receipt and Project isolation.
- `dist/project-coordination/openui/results.json`: packaged WKWebView rendering, persisted controls and one signed action with zero authorization failures.
- `dist/project-coordination/swift-test.log`: 86 passing Swift tests.
- `dist/workflow-all-smoke/results.json`: ten passing production web smoke modes and adjacent per-mode evidence, including pointer movement, resizing, bounds, collapse/reopen and reset on desktop/mobile.
- `dist/workflow-inspector/results.json`: responsive UI, short mobile inspector, keyboard tabs/move/resize, wheel/keyboard scrolling and screenshots.

All 41 responsive UI check groups passed, including the inspector at 320×560 and 1440×900, keyboard tab activation, keyboard move/resize, collapse/reset and wheel/keyboard access to bottom content. All 11 production OpenUI regression groups also passed. `dist/workflow-inspector/verification.json` summarizes the final checks and healthy previews.

The inspector smoke explicitly sizes Chrome's native headless window to contain its emulated viewport. Without this, DOM hit-testing accepted the mobile panel's coordinates while native scrolling reported them out of bounds. The final test uses ordinary wheel input and the strict full-visibility assertion without timing sleeps.

## Final build and runtime

Rust workspace check and Clippy with warnings denied passed. All 568 Rust tests passed; two live-account tests remain intentionally ignored. Bun production build, TypeScript, ESLint and 20 Bun tests passed. The final packaged app passed full native smoke and OpenUI smoke again; strict code signing, helper binary UUIDs and all 185 packaged panel assets match the final build.

Both disposable previews were restarted and are healthy. Web retains `http://127.0.0.1:53521/#/workflows/work_fecd321802d71501714a9e102b5f6a9e`; the native app runs from `dist/project-coordination/app/RushDino.app`. Native accessibility inspection confirmed Connected status, the Main composer and the expected provider setup state. Runtime records are `dist/workflow-inspector/preview-health.json` and `dist/project-coordination/preview-health.json`.

## Repeatability

Build `web/` with Bun before compiling Rust, then keep the asset directory fixed until all Rust tests and doctests finish. Browser fixtures use disposable homes and a mock completion provider. Native full smoke also uses a disposable home; offline provider failure is an expected terminal outcome in the stopped-request scenario.

The ten web modes are the default smoke plus `--tasks`, `--workflows`, `--script-workflows`, `--model-choice`, `--project-files`, `--project-documents`, `--scroll`, `--questions` and `--skills`. Development-gateway and localhost-hostname variants were not rerun in this follow-up. Physical VoiceOver traversal and performance benchmarking remain outside this UI refactor.

## Follow-up: remove the resize handle

Removed the bottom-right resize button and its pointer/keyboard handlers and styles at the user’s request. Header movement, automatic viewport bounds, collapse and reset remain available. The design mock and existing smoke cases now match these controls.

The production Workflow smoke and all 41 responsive UI check groups passed after this change. Updated screenshots and UI results are in `dist/workflow-no-resize/`; the earlier resize checks above describe the initial inspector refactor.

Follow-up validation also passed TypeScript/build, lint, mock-script syntax, and the three required Rust workspace checks (568 tests passed; two live tests ignored). Both disposable web preview services were rebuilt/restarted and returned healthy responses. See `dist/workflow-no-resize/verification.json`.

## Follow-up: anchor the inspector and expand the canvas

The Workflow details panel now stays at the canvas’s bottom-left corner, including collapsed and mobile states. Removed manual movement, position reset, geometry state and the unused popup stylesheet. Removed the visible objective/subtitle block; the breadcrumb retains the objective and a screen-reader heading remains. The canvas now fills the page below the workspace breadcrumb. The design mock already used that full-canvas layout and now reflects the fixed panel controls.

The production Workflow smoke passed its bottom-left alignment checks at desktop and short mobile sizes, through collapse/expand and viewport changes. All 41 responsive UI checks passed, including wheel/keyboard scrolling and bottom content. Manual browser dragging moved the graph while the panel remained anchored. Updated UI evidence is in `dist/workflow-anchored/`.

Anchoring follow-up validation passed TypeScript/build, lint, mock-script syntax, and all three Rust workspace checks (568 tests passed; two live tests ignored). The backend and web gateway were rebuilt/restarted on their existing preview ports and both returned HTTP 200 from health checks. See `dist/workflow-anchored/verification.json`.

## Follow-up: center the graph and animate the inspector

The graph now centers its scaled bounds in the canvas area reserved above the inspector. Initial load, Fit graph, viewport resizing and inspector collapse/expand all use that area; resizing resets manual pan/zoom so stale camera state cannot hide nodes. Pointer panning and zoom controls remain immediate. The inspector animates height, content opacity/offset and its chevron over 220 ms, while the canvas boundary and graph follow the same motion. Collapsed content stays mounted but is inert and excluded from accessibility; reduced-motion preferences switch directly to the target layout. The design mock mirrors centering and panel motion.

Before the change, the single-node preview’s graph center was (360, 146) while its canvas center was (804.5, 294). The extended production Workflow smoke now verifies centered bounds clear of the inspector, intermediate animation heights at desktop and short mobile sizes, and immediate reduced-motion geometry. It passed; motion-aware scrolling checks wait for the actual panel transition to finish rather than assuming immediate expansion. Evidence is in `dist/workflow-centered/`.

Final centering/motion validation passed TypeScript/build, lint, all 41 responsive UI groups, the production Workflow smoke and the three Rust workspace checks (568 tests passed, two live tests ignored). The initial workspace run reported one `execution_failed` outcome in the existing directory/symlink-swap race test; both its isolated rerun and the full unchanged-suite rerun passed. No filesystem logic or test assertions were changed. The rebuilt backend and gateway restarted on the existing preview ports and both health checks returned HTTP 200. See `dist/workflow-centered/verification.json`.
