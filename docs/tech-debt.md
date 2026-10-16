# Tech debt

Gaps we shipped with on purpose. Each entry says what is missing, why it matters and how to close it; delete the entry when it is fixed.

## Shell safety (ADR 0017, 0018)

- **The Jev risk bars rest on a small sample.** `JEV_RISK` (0.5) and `JEV_RISK_FLAGGED` (0.3) in `crates/agent/src/danger.rs` were measured with the real Jev on 33 commands: everyday ones scored 0.11 or less, dangerous ones 0.95 or more, and ten borderline ones spread from 0.05 to 0.96. Re-run `TYPESAFE_API_KEY=... cargo test -p rushdino-agent --test it jev_calibration::` when the question, the bars or Jev's model change, read `target/tmp/jev_calibration.json`, and add cases from real traffic (scores are logged at `info` with the redacted command).
- **Every command that is not plainly read-only waits up to two seconds for Jev** and is sent, redacted and cut to 4000 bytes, to TypeSafe. Redaction covers known secrets and common secret shapes only. Ideas: a wider `shell_danger::plain` list, caching a verdict per command, starting the call while the model is still streaming.
- **The detector is a heuristic.** `shell_danger.rs` is a denylist plus a short read-only allowlist. A dangerous command it does not recognise, and Jev rates safe or cannot judge, runs. Without a TypeSafe key nothing else judges it. `SENSITIVE` also flags a project's own `.npmrc` or `.env`, which then asks.
- **What the fence does not stop.** `bash` and the coding agent can still read secrets outside the runtime home (`~/.ssh`), send data over the network, and delete inside the workspace or a linked folder. Closing the first two means a read denylist (breaks git over SSH) or a network policy (breaks `git push`, `npm install`).
- **The fence depends on `sandbox-exec`, which Apple marks deprecated.** It still ships and other agents use it, but nothing supported replaces it for one child process (ADR 0018). If it goes, every command that can write asks. A VM backend (Apple Containerization runs Linux only) or a separate macOS user would be the options; both change what the shell can run.
- **Package caches outside `HOME_CACHES` fail on their first write** (`go`, `pnpm`, `gradle`, ...) until `crates/agent/src/seatbelt.rs` names them.
- **SwiftPM fails inside the fence** (`sandbox_apply: Operation not permitted`) and needs `--disable-sandbox`. `bash` appends a note; Claude Code gets none, so only the `coding_agent` description tells the model.
- **Real coding-agent protocol compatibility needs release fixtures.** The Claude fence was previously checked by hand. Structured Claude/Pi traces, per-run Claude hooks, Pi permission bridging, and process cleanup now have subprocess and chat integration tests; these fixtures do not verify a paid model session or every installed CLI version. Pin supported CLI versions and add opt-in real-CLI smoke tests without storing credentials or full transcripts. See [coding-agent observability](coding-agent-observability.md).
- **Project folder shell-write eligibility is checked at execution.** Admission now rejects missing, unreadable, non-directory and relative paths before saving new or changed folders. `coding_agents::writable_folder` still rejects unsafe write roots only when a shell or coding agent uses them; registration does not promise shell-write access.
- **`bash_sandbox` writes to the real home.** It creates `rushdino-sandbox-*` directories and, if the fence fails, `~/.rushdino-sandbox-probe`, because the server reads the user's `$HOME` and a checkout under a hidden directory (`.worktrees`) is refused as a project folder. Let the test pass the home to the server instead.

## Model selection (ADR 0019)

- **Inbox polling checks the engine's provider before choosing a provider for each message (ADR 0021).** `InboxDispatcher::pending_agents` can hold subscription work behind the engine's API-key cap. Resolve admission for the selected message before claiming it, and carry that provider/model into execution; preserve pending messages on admission refusal without replaying messages that already ran tools.
- **The last chat pick lives only as long as desktop run history.** It is read from `runtime_runs`; if those rows are pruned, background work falls back to the first profile that resolves. Project requests retain their admitted profile, model and thinking policy separately.
- **Auto adds up to two seconds to each Main chat message.** Jev's tier choice was checked on four messages with the real API (greetings to `fast`/`low`, hard tasks to `deep`/`high`); how it splits the middle between `balanced` and the ends is unmeasured. Add cases to `jev_calibration::jev_routes_easy_and_hard_messages_to_different_tiers` and read `jev_routing.json`.
- **The missing-key warning is untested in the app.** `hasTypeSafeKey` is compiled but no test or smoke step asserts the picker or the panel text.

## Agent runs

- **A streamed turn drops the text the model writes before a tool call.** `stream_reply` in `crates/agent/src/react_loop/model_turn.rs` clears that text when the first tool call arrives (sending `AssistantReset` so the app retracts it) and ignores text after it, so the saved assistant message carrying the tool calls has no content. The blocking path keeps the provider's text. The retraction dates from the first streamed loop (`a436c9f5`); no test or ADR says history should lose the text. Keep it in `response.content` and retract only the display.

## Providers and auth

- **OpenRouter sign-in is outside `rushdino_auth::sign_in`.** `routes/openrouter_oauth.rs` drives `oauth_pkce::openrouter` itself and stores the API key it returns, while OpenAI and Anthropic go through `sign_in::start` and `complete`. Give `complete` an outcome that is a key rather than tokens and route OpenRouter through it.

## Tests and tooling

- **Flaky under a full parallel run.** `spend_cap::global_daily_cap_pauses_workflows_skips_cron_and_warns_interactive_turns`, `telegram_feedback::telegram_feedback_tracks_accepted_runs_without_blocking_replies` and the CLI tests `desktop_traces::desktop_inspects_nested_executions_and_their_evidence` and `execution_recovery::interrupted_executions_recover_and_reconcile_without_replay` each failed once on a loaded machine and pass alone.
- **`jev_memory` sets `TYPESAFE_ENDPOINT` on the test process**, against the [test isolation rule](../CODING_STANDARDS.md#testing). Move it to `start_server_with_env`, as `jev_shell` and `model_routing` do.
- **Untested paths.** The streamed ReAct loop's Project checkpoint flush, auto-pause inside a Trial home, and the shell fence's deny-all profile when a path cannot be written into Seatbelt (`seatbelt::fenced_command`) have no test.
- **The window-chrome smoke is outside the gate.** `RUSHDINO_WINDOW_CHROME_ARTIFACT_DIR` runs `windowChromeRoundTrip`, which opens a real window and takes focus, so `./scripts/build-and-run.sh smoke` does not run it.

## Left in the dev snapshot

Commit `b983841f`, in the history of `dev`, holds uncommitted work from before the macOS redesign. Its project discovery, Telegram feedback, quota refresh and OAuth hardening are ported; this is what is not, read with `git show b983841f:<path>`:

- **Chat run lifecycle.** `ChatRunSummary` and `chatRunsByTrace` (from `/api/sessions/:id/runs`), a `ChatFailure` that keeps the partial reply, `stopRun` waiting for the run to end with a "Stopping…" status, accessibility announcements and per-day separators (`ChatView`, `ChatRunStatus`, `AppStore+Chat`). Dev shows an unanswered-turn card with Retry and stops fire-and-forget.
- **Narrow layouts and accessibility labels.** `PagePanel` with `workspaceContentWidth` for Telegram, Machine, token and tool-quality views, and labels on refresh, upload, collapse and dismiss buttons. Dev uses `ViewThatFits` and `Columns`.
- **Settings server connection.** A check, retry and restart of an owned server, and an `AppPreferences` store with a hardened notifier.
- **Smaller.** The Workflows source filter and the Agents member search (dev dropped both), a "Reconnect this profile" hint when quota returns 401, a "Project Chat" button that opens the Project's own conversation in the dock.

Not worth porting: the approval and Decisions screens, `AppIcon`, the 3D knowledge graph and the snapshot's brand tokens, all redone or removed in dev.

## Web workspace

- **Web supports Main, Tasks, Workflows, Projects, Agents, Team Activity and Settings.** The broader native mock also contains Automations, Brain, Learning, Experiments, Machine and Channels; those screens and the full native Settings sections have not been ported. Chat places compact live spending in its fixed header and Identity editors in Settings → General. Its four runtime stacks show context, active background tasks/sessions, MCP connectors and host activity. Context uses the latest provider usage with trace estimates scaled to reported input, brand chart colors, and explicit unavailable states; the runtime does not expose a compaction reserve or separate MCP/system tool token totals. Host sampling is demand-driven and browser polling stops when the stack is closed or the tab is hidden. Messages with persisted trace links expose the three-column trace browser with paginated recent-trace filters, totals, collapsible span timeline, failure ancestry and per-span model/attribution/input/output details; active traces refresh while the viewer is open. On desktop the compact runtime stacks open by default and share the chat canvas in a permanently reserved 304px space; toggling them preserves the transcript/composer position and the anchored header controls. Chat content is at most 640px wide. The outer workspace shell has square corners on every viewport. The inner workspace panel keeps only a left divider while navigation is expanded and removes it when collapsed. Mobile uses an independent Sheet. Stack expansion survives closing and reopening without clearing the draft. Web and desktop share the server model catalog and persisted Main chat profile/model preference; web model selection saves immediately through production and development gateways, including localhost and 127.0.0.1. Context metrics honor the configured runtime token cap and model window; changing the cap reloads the engine. Sending a message explicitly resumes bottom following. Chat follows the bottom only while the reader is there; incoming exchanges preserve a scrolled-up position, and Thinking is replaced when the reply arrives. Its composer matches native spacing and control proportions; the add button and `/` picker select run-scoped skills, while file attachments and dictation remain pending browser integrations. Workflow deletion is available to Main through the version-checked `workflow` delete action and from the detail toolbar for idle drafts and settled terminal runs; a confirmation dialog removes it from lists and Project links while preserving audit, cost, files and chat. Active or unresolved work must be settled first. Workflow lifecycle receipts now use readable outcomes with bounded verifier summaries and unmet criteria; web presents historical technical receipts with short link labels. Workflow Criteria now reads the final verifier report per criterion, shows its summary and exact source quotes, opens the source node, and explains missing or unreadable results without exposing raw payloads. Tasks uses one horizontally scrolling four-column board with combined search, project and status filters; cards retain lifecycle controls and detail links, and Done includes completed and cancelled tasks. It does not offer drag-and-drop state transitions. All workspace pages now share the mock’s borderless 36px header, 13px breadcrumbs and 28px icon controls. Desktop and mobile navigation now share the mock’s row, group, hover and footer geometry; long Project names truncate within the scrolling list while the footer stays fixed. The web shell includes search, sidebar collapse, a vertically centered live autonomy switch and an opaque sticky mascot row that keeps transcript text clear; Agents uses one shared team grid and Settings separates General from Providers. Background work exposes status filters, request/result details, timestamps and parent/child relationships from runtime snapshots. Keep unsupported screens out of navigation until their workflows and API integrations are implemented and verified.

## Typed Workflows

- **Web Workflow revision does not author graph topology or contracts.** It preserves the complete existing graph while exposing objective, criteria and agent instructions. Template forms now support schema-defined nested objects and arrays, including optional groups, defaults and item limits; ambiguous multi-type schemas and arbitrary new object keys still need dedicated form controls.

- **JSON contracts use a bounded subset of JSON Schema.** Unsupported keywords are rejected at admission; references and combinators require a deliberate validator extension and compatibility tests.
- **Registered functions are read-only.** `json.identity`, `library.read` and `library.search` are available. Managed-document writes and arbitrary custom function registration need their own effect/recovery contract before admission.

## Project document visibility

**Project documentation instructions still disagree.** The legacy Library research skill and Project tasks prescribe managed Library paths, while `setup-project-docs` prescribes in-place repository documentation. A live Project Main trace asked for Library-write permission without attempting a write, after reading the generic workspace-only `write` description. The Project Library guard already permits writes to that Project's managed folder, excluding approved Specs and uploads; tool descriptions now expose that exception. Question answers only supply data and cannot grant permissions. Align the remaining task and skill instructions with the intended in-place workflow.

The bundled `setup-project-docs` skill now guides explicit in-place documentation setup, existing instruction routing and lazy Glossary/ADR conventions. Linked Markdown discovery and browsing now track registered Project roots; root Project `AGENTS.md` now loads automatically into frozen Project context for coordinators, delegates and newly admitted Workflow agent nodes. Generic context no longer calls every agent PM or prescribes managed folders for repository documentation. Automatic runtime delivery of nested `AGENTS.md` for the exact file/task scope remains pending; agents currently read those on demand. Older document skills still prescribe managed paths; align those remaining instructions with in-place setup.

The web Project now follows Overview, Workflows, Library and Activity, with the native header (Link Workflow and Talk to Dino actions) and compact two-column Overview (work on the left, cap and folders on the right). Overview
exposes live Specs and links to Library, where operators read draft/current
revisions and decide submitted revisions through the existing Spec lifecycle. Revision state appears once rather than repeating Draft in the summary, history tab and metadata.
Library uses a shared Documents toolbar (All, Project files, Specs, Needs review, Uploads), one name/title search and a persistent collapsible folder tree showing actual registered roots and managed specs/, uploads/, and retired/ groups where needed. File leaves show names, titles and states; selecting a Spec or upload opens an inline reader beside the tree. Search reveals matching branches; on mobile the tree stacks above the reader. Approval, revision history, retry and stale-data states remain available in place.
Uploaded documents open their bounded extracted text through the authenticated
Project upload reader. Draft editing/submission stays agent-owned; rich-file
extraction/upload stays native. Linked Markdown documents now appear in their real folder tree and can be read in place through scoped endpoints. Generic non-Markdown Library browsing and Knowledge views remain unported; Parts and document ordering remain proposed in ADR 0011.

## Team visibility

Project completions now wake a durable Main synthesis turn in the originating
chat lane. Raw coordinator reports remain in their Project sessions and traces;
the chat receives Main's answer. This does not change ordinary async inbox
routing below.

- **Ordinary async inbox replies do not wake Main.** They remain durable inbox rows until Main checks its inbox. Main synthesizes results it has read; there is no automatic follow-up synthesis run for ordinary inbox replies. A follow-up must bind the originating request and serialize with Main, with durable delivery deduplication and restart recovery.

- **Team Activity covers inbox exchanges.** Internal `project_main` coordinator jobs are excluded by provenance before pagination and detail lookup; they remain durable for execution and recovery. Teammate handoffs are still visible. Isolated Workflow agent sessions cannot send team messages; their execution is visible in traces and Background work rather than the communication feed. The web view maps the current team with looping Lottie avatars (including Dino), role tags and directed inbox connections; only processing exchanges animate. Nodes filter the inbox and exchange chips open the latest message in a directed pair. A unified view linking inbox handoffs to runs, Project sessions and Workflow attempts is still missing.

## Task processing

Tasks now own requests and criteria separately from reusable Workflow guidance
and the execution graphs generated for individual phases. Web provides the Task
board, phase history and process catalog; Main uses the same service through the
`task` tool. Legacy graph runs remain in Execution history. Automation entry
points for this model are deferred; existing cron graph execution is unchanged. Schema 4
runs PM-managed fixed/adaptive script processes with node and whole-workflow
validators. Adaptive continuation batches stay within the phase; immutable
catalog approvals and attempt/stage command bindings preserve recovery evidence.
The confined Supervisor must be qualified and enabled. Local coding-session
adapters currently support Claude Code and Pi; other CLIs require an adapter.

- **USD budgets do not see local coding-agent sessions (ADR 0030).** Claude Code and Pi sessions launched by Script nodes bill their own accounts outside the spend ledger, so a Task or Workflow budget cannot stop them. Meter their reported cost into `spend_ledger` under the Workflow, or refuse scripted coding sessions when a budget is set.
- **A Task's budget does not stop Main's own turns about it.** Only planner calls and child Workflow node calls count. Attribute `task` tool turns to the Task if operators expect the budget to cover them.
- **Long runtime homes can exceed macOS's Unix socket path limit.** A script browser smoke under the default long temporary directory failed before launch with `sandbox_unavailable`; its disposable home now uses `/private/tmp`. Backend qualification should detect this path limit before accepting work or use a shorter private control-socket location.
- **CLI version probes can time out under concurrent browser load.** `coding_agents::coding_agents_reports_install_and_sign_in_state` returned a null version once during a full workspace run with simultaneous Chrome smoke runs. Keep the three-second production probe bound; isolate browser load when verifying the exact fixture version.


- **Factory runs still require bounded handoffs.** Long coding sessions can exhaust the cumulative session reservation; uncertain attempts need trace inspection and explicit reconciliation before continuation. This run also exposed nested macOS sandbox restrictions for full CLI/browser checks. The operator verified the same candidate externally rather than relaxing containment. Split future delivery templates into smaller implementation/check stages with durable evidence handoffs.
