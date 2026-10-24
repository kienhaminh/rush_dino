# Local web acceptance

Operator and channel delivery owns the browser adapter. Existing Rust/Swift proofs cover runtime persistence and policies; they cannot detect browser request signing, DOM rendering, route races, or browser-only CSRF.

| Contract / credible regression                                                  | Primary proof                                                    | Decision and distinct value                                                           | Evidence                                  |
| ------------------------------------------------------------------------------- | ---------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ----------------------------------------- |
| Local gateway preserves authenticated request bytes, query and upstream errors  | `server.test.mjs` actual HTTP tests                              | Add before implementation: browser cannot attach desktop HMAC or keep operator secret | `bun run --cwd web test`                   |
| Untrusted websites cannot use the signed gateway                                | `server.test.mjs` origin/host/path cases                         | Add before implementation: gateway is a new credential boundary                       | `bun run --cwd web test`                   |
| Chat submit, reload, cancel and question delivery use durable runs              | browser smoke with real Rust server and controlled LLM transport | New browser composition; no replacement runtime implementation                        | Replay procedure in README; results below |
| Project and Agent edits and settings persist through browser reload             | browser smoke with real Rust server                              | New browser forms and serialization                                                   | Replay procedure in README; results below |
| Native layout, light/dark, empty states and narrow screens remain usable       | browser inspection and captured screenshots                      | Manual UI proof; no source-string assertions                                          | Results below                             |

The UI follows the [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) canvas on Claude Design and native brand tokens. Current scope: Chat, Projects, Workflows, Agents, Team Activity and Settings. Native-only lifecycle, dictation, Telegram and other workspace sections remain outside this version.

## Verified result

- `bun run lint`, `bun run build`, `bun run format:check`: passed (strict TypeScript, ESLint React rules, Vite production bundle).
- Gateway real HTTP suite: 8 cases passed under Node 22.16.0; static confinement, fresh HMAC byte/query preservation and auth-header replacement, Host/Origin/Fetch-Site refusal, 2 MiB limit, disconnect cancellation, development origin, and loopback-only upstream admission.
- Production browser proof: `python3 web/scripts/smoke.py`, passed all 8 contracts. Evidence: `dist/web-smoke/20261006-170356/results.json`, browser screenshots and Rust/gateway/LLM logs. All homes are disposable; no real operator home or credentials used.
- Vite development browser proof: `python3 web/scripts/smoke.py --dev`, passed all 8 contracts. Final UI evidence, including the existing app icon: `dist/web-smoke/20261006-170938/results.json` and screenshots. One screenshot capture required the bounded Chrome timeout retry; behavioral assertions passed unchanged.
- Workspace `cargo check --workspace`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`: passed with `RUSTC_WRAPPER=` because sandboxed sccache returned EPERM. The test run required loopback permission; the server integration suite reports 198 passed and 2 ignored. No Rust changes belong to this web feature.
- Browser/IAB unavailable; Chrome connector returned `ERR_BLOCKED_BY_CLIENT` for loopback. The retained smoke script uses headless Chrome CDP, matching the existing repository screenshot approach.

## Visual inspection

Reference: the RushDino Mock canvas, rendered to `native-design-reference.png`. Implementation inspected through `view_image` at 1180×780 and 390×844, including chat, Project detail, Agent files, Settings light/dark and mobile drawer.

| Comparison          | Evidence and decision                                                                                                                                          |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Palette             | Native chrome/canvas/surface/text/accent hex values reused; light and dark Settings screenshots remain neutral with one indigo action.                         |
| Layout              | 240px rail, 4px outer gutter and flush content panel match the desktop skeleton. Browser toolbar intentionally replaces native window controls.                |
| Typography          | Native system font family, 13px controls, larger page heading and readable 14px transcript; inspected Agent files and settings labels.                         |
| Containers          | Projects/Agents use rows and disclosures; Settings uses horizontal sections. No decorative dashboard tiles.                                                    |
| Identity            | Existing RushDino app icon reused; initial letter placeholder removed during visual review.                                                                    |
| Responsive behavior | 390px chat has no horizontal overflow; sidebar drawer closes after choosing a route. Composer and form controls remain usable.                                 |
| Copy                | Supported routes use Main, Projects, Agents, Settings; labels and form actions correspond to real endpoints. No invented metrics or sample data in shipped UI. |

Intentional first-version differences: HTTP Run polling instead of token streaming; text-only transcript rendering; four selected routes; generic Talk to Main shortcut; new OAuth pairing and explicit API-key deletion remain desktop/CLI flows. Existing configured OAuth profiles can be selected for chat.

LLM behavior was verified with a controlled transport against the real Rust runtime. Live provider credentials, provider verification requests, and the complete browser loading/error state matrix were not exercised.

## Run-scoped skills

`python3 web/scripts/smoke.py --skills` installs and edits a skill through the real API after chat initialization, selects it with the keyboard, and verifies the mock provider receives its instruction marker. It also deletes a selected skill before admission, checks the draft/chip survive the error, reinstalls it and retries, then checks removable chips on mobile. The browser controls only the UI; the real Rust admission, SQLite and provider adapter own selection and loading. Screenshots and `results.json` are retained in the printed temporary evidence directory.

Queue/version immutability, next-turn isolation, disabled/missing/count refusals and lightweight catalog compatibility are owned by `crates/server/tests/it/selected_skills.rs`. Manager/tool tests cover live disk changes, bounds, malformed files and read-scoped tool discovery.

Verified on 2026-10-09 at 1180×780 and 390×844. Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-8k448mmh/results.json` and the three `chat-*-skill*.png` screenshots. All three skill browser contracts passed with no browser exceptions or console errors. Frontend lint, production build and the eight gateway tests passed.

Final workspace verification passed: `cargo test --workspace` (450 passed, 2 ignored live-provider tests), `cargo check --workspace`, and `cargo clippy --workspace -- -D warnings`. Trial Variants retain frozen skill subsets and reject live skill discovery/loading.

Skill picker visual refinement: a composer-width slash menu with icon, name and truncated description on one row. There is no separate search field or instructional footer. Typing `/name` keeps focus and query text in the composer; arrows navigate, Enter adds a chip and consumes only the command token, and Escape dismisses. Browser evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-3y0bxct0/`. The four browser contracts cover friendly error/Retry, exact input-surface alignment, compact rows, preserved surrounding text and URLs, keyboard selection, real provider skill context and mobile viewport fit. Frontend lint/build and workspace check/Clippy/tests passed (450 tests, 2 ignored live-provider checks).

### Agent question choices (2026-10-09)

`python3 scripts/smoke.py --questions` runs a disposable Rust server and real browser. It checks required selection, multi-select defaults, distinct label/value submission into the resumed run, and long-choice popup bounds at desktop/mobile widths. Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-kd1f20fe/` contains `question-select-desktop.png`, `question-select-mobile.png`, and `results.json`. Native question selects now use the shared shadcn Select popup.

### Versioned agent forms (2026-10-09)

`python3 scripts/smoke.py --questions` now covers the version-1 form contract:
all nine field types (including a required legacy boolean with a false answer), section grouping, responsive columns, defaults, required answers,
conditional visibility and hidden-answer omission, transport-error retry preserving
edits, real run resumption and cancellation. The focused browser fixture uses
radio, checkbox, date, integer, text, textarea, single and multiple select fields.
Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-pif1p1yb/` includes desktop/mobile dropdowns, `question-form-retry-mobile.png`, and `results.json`. All browser contracts passed without console errors or exceptions.
The server validates schemas before queueing and typed answers before consuming
pending requests. Native compatibility is checked with `swift test` and the
isolated native smoke bundle. See [agent forms](../docs/agent-forms.md).

Native smoke limitation: the isolated app/server bundle built successfully, but the full smoke stopped with HTTP 409 during Project coordination, before its question round trip. Native model tests pass; the web form round trip is verified independently against a disposable real server.

Final form verification: workspace Rust check and Clippy passed; workspace tests passed (462 tests, 2 ignored live-provider tests). Frontend lint/build, the disposable browser form round trip, and 81 Swift tests passed. The native smoke limitation above remains.

### Direct project navigation (2026-10-09)

Projects open from the sidebar list or workspace search. There is no standalone Projects index route or search entry; the Project breadcrumb category is plain text. The sidebar + opens New project, and deletion returns to Main chat. Project browser fixtures create through the sidebar. Project document smoke passed with evidence in `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-ju7rvbcv/`.

### Linked Project Markdown (2026-10-09)

`python3 web/scripts/smoke.py --project-files` creates a Project through the sidebar with a disposable source folder. It verifies automatic Markdown discovery, the original folder hierarchy, dependency/non-Markdown exclusion, original-file reading, search/filter, and Refresh after files are added, edited or deleted. Desktop (1180×780) and mobile (390×844) screenshots were visually inspected. Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-nt9sry5u/`. The contract passed without browser exceptions or console issues. Files remain in the linked folder and are not imported as Specs or injected into prompts.

Focused Rust coverage checks immediate indexing on Project creation/folder linking, Git ignores, cross-Project/path confinement, missing roots, invalid UTF-8, and scan limits. See [Project Markdown discovery](../docs/project-documents.md) for the contract and limits.

The existing `--project-documents` regression also passed all 13 contracts, covering Specs, revision review, upload reading, shared filters/search and mobile layout. Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-nabj18_y/`. Frontend lint and production build passed.

Final workspace verification passed: `cargo check --workspace`, `cargo clippy --workspace -- -D warnings`, and `cargo test --workspace` (465 passed, 2 ignored live-provider checks), using `RUSTC_WRAPPER=`. `git diff --check` passed. The operator's running backend was not restarted by this verification; the new endpoints require the rebuilt backend.

### Document Markdown reader and tree cleanup (2026-10-09)

The synthetic `library/` folder was removed. Populated Specs/uploads appear directly in the tree; the All view omits empty managed groups. Project Markdown, Spec bodies and Markdown uploads use a dedicated CommonMark/GFM reader, with YAML frontmatter behind a Metadata disclosure and the existing code-copy control.

`python3 web/scripts/smoke.py --project-files` passed against a disposable real backend. The fixture exercises semantic tables, nested/numbered lists, quotes, disabled task checkboxes, emphasis/strike, inline and fenced code, exact frontmatter, safe links, and inert raw HTML/JavaScript links. Wide tables scroll inside the mobile reader without widening the page. Visually inspected desktop/mobile evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-6mqnown5/`. No console issues or browser exceptions were recorded. Frontend lint/build passed.

Final renderer evidence after composing the existing shadcn Table components: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-yguh6_fg/` (desktop/mobile screenshots inspected; no console issues or exceptions). The 13-contract Specs/uploads regression passed with the new top-level hierarchy; its retired-Spec assertion was corrected to reflect the fixture's reinstatement, while the retirement step still verifies nested retired documents. Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-1twji7a4/`. Frozen Bun installation, frontend lint/build and workspace check/Clippy/tests passed (465 passed, 2 ignored live-provider checks). `git diff --check` passed.

Linked Markdown reader header cleanup: removed Back to documents, repeated filename, source path and read-only metadata from the linked-file reader; the selected tree row identifies the file. Loading/error/empty/deleted-file states remain. Frontend lint/build and the existing `--project-files` browser smoke passed. Desktop evidence inspected at `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-yib7t3rb/`. Rust sources remain unchanged from the preceding passing workspace check/Clippy/465-test run.

### Workflow Project binding and graph UI (2026-10-09)

Replay with `python3 web/scripts/smoke.py --workflows`. The disposable real-server/browser scenario covers explicit Project selection from desktop Main, Project and chat links, readable historical Workflow receipts with short link labels, graph dependencies and node evidence, execution and verification, mixed per-criterion verifier results with exact quotes and source-node navigation, malformed/incomplete report fallback with raw output, Project-scoped template saving, missing-ID recovery, mobile bounds and legacy schema compatibility. Rust `project_workflow_specs` owns trusted-scope refusals and Spec admission for create and HTTP/tool revisions.

Verified: all nine Workflow browser contracts passed with no uncaught exceptions. Evidence: `/var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-web-evidence-yvtzv7hv/` (`result.json`, desktop/mobile and legacy screenshots). Workspace check, Clippy, and tests passed (469 passed, 2 ignored); web lint/build and touched-file formatting passed. Backend was rebuilt, restarted, and confirmed `status=ok`, `chat_ready=true`.
