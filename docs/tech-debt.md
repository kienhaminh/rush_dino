# Tech debt

Gaps shipped on purpose, one line each. Delete an entry when it is fixed; add the reason and the way to close it in the commit or issue that records it. Earlier detail is in `git log -p docs/tech-debt.md`.

## Agent identity

- **Generated teammate avatars are deferred.** Web and native use initials until a replacement identity mechanism is designed; personality and the branded Dino mascot remain (ADR 0097).

## Shared interactive panels

- **Panel appearance is sent at mount.**
- **The native panel still draws a box.**
- **Select popups can clip in a short web panel.**
- **Native wheel scrolling over an inline panel is unverified.**
- **Real-model panel layout reliability across providers is unmeasured.**
- **VoiceOver, full focus traversal, cold-start timings and panel memory footprint remain release gates.**

## Inline UI (ADR 0038)

- **Input values reset on reload.**
- **macOS shows the fallback text.**
- **No streaming compile.**
- **Inline components carry no entity data or actions.**
- **Real-model use is unmeasured.**

## Shell safety (ADR 0017, 0018)

- **Shared temp serialization covers agent shells in one runtime home only** (ADR 0093); Background processes, separate runtime homes and external programs can still race those writes. Extending coordination requires those execution owners to join the same scope without deadlocking shells that start and wait for them.
- **Shell scripts can still wait cyclically for another shell's effects while holding temp.** Literal run waits use the non-shell path and blocking agent HTTP waits are refused; arbitrary polling or file-based dependencies need a declared dependency model or isolated temp filesystems before they can be detected safely (ADR 0093).
- **Repository CLI observations still need semantic review.** Git-backed inspection can execute configured helpers, including text converters; it must disable those execution paths before joining the deterministic CLI read-only fast path.

- **Durable CLI endpoints assume a stable server port.** An already running shell keeps the endpoint supplied at activation. A restart that changes the API port (including a newly assigned port 0) cannot update that process environment; endpoint discovery or capability invalidation is needed before supporting that recovery scenario.

- **A crash after an approval is claimed but before its shell launch is durable can lose that continuation.** A single unchanged claimed snapshot now settles as outcome unknown; closing the execution window needs an atomic execution intent and approval-claim handoff. Merged snapshots with multiple claimed approvals remain conservative. Pending and answered-but-unclaimed approvals remain recoverable.

- **Reviewer evidence is bounded and tool-free.** Unknown script contents or missing authorization cannot be investigated by the reviewer; they fail closed. The direct operator's immutable reference window is bounded and may not contain an earlier target proposal; legacy or delegated runs may have none. Missing scope requires a concrete operator decision or clarification rather than promoting historical messages into authority. Adding read-only inspection requires a separately confined review session and evaluation before enabling it.

- **Queued agent messages lack verified approval provenance.** Auto Review refuses commands needing review in those messages until an operator-authorized task can be carried durably through the queue.
- **OAuth token refresh does not yet share the cross-process credentials lock.** Concurrent credential updates can overwrite each other; token refresh must join the lock without re-entering it during runtime reload.
- **Shell confinement cannot exclude same-user filesystem races.** A separate filesystem or OS-principal boundary is needed to prevent another local process from swapping protected paths after launch checks.

- **The Jev risk bars and risk-tiered reviewer thresholds rest on a small sample.** Routine-work and sensitive-action thresholds are product policy choices, not calibrated guarantees. Expand the real reviewer evaluation beyond its targeted cleanup, authorization, scope, injection and hidden-effect cases before claiming broader calibration.
- **When Jev is enabled, commands outside the read-only fast path wait up to two seconds and are sent, redacted, to TypeSafe.**
- **The shell danger detector is a heuristic.** With Jev disabled, Standard relies on it to choose human approval; Auto Review adds independent Jev review only after a command reaches the approval gate.
- **The fence does not stop reading secrets outside the runtime home, network egress, or deletes inside the workspace.**
- **On macOS the fence depends on `sandbox-exec`, which Apple marks deprecated.**
- **The Landlock fence lists split folders when a command starts** (ADR 0018): an entry created later directly in the runtime home or one of its ancestors (or a temp root that holds the runtime home) is closed to a running command or Background process, and a command whose workspace is the runtime home (Main outside a Project) cannot create new files directly in it. Mount namespaces would lift this where unprivileged user namespaces are allowed.
- **The Landlock fence does not cover `chmod`, `chown`, timestamps or extended attributes, nor listing:** a command can change the mode of the runtime's database or a file outside its roots, and see the names in `.supervisor`.
- **On Linux a package cache that does not exist yet cannot be created inside the fence;** Seatbelt allows creating a listed cache.
- **Linux before 6.2 (Landlock ABI below 3) has no fence,** so every command there asks unless it reads no file contents.
- **Environment setup hooks are fenced by Seatbelt only;** on Linux they run unfenced.
- **Only `/healthz` and the macOS Settings show the shell fence;** the web Settings does not show which fence applies (`shell_fence`) or that every command asks without one.
- **Package caches outside `HOME_CACHES` fail on their first write.**
- **SwiftPM fails inside the fence**
- **Project folder shell-write eligibility is checked at execution.**
- **`bash_sandbox` writes to the real home.**

## Runnable environments

- **Reads stay open in service domains.**
- **Handoff runs outside the fence and past the kill switch.**
- **Pull requests need GitHub.**
- **Final rows wait 30 days.**
- **Setup is not supervised.**
- **Service logs stop at 64 MiB per launch.**
- **The kill switch does not stop environment services.**
- **Only released environments expire.**
- **A server restart stops ready environments.**
- **Workflows cannot restart an environment.**
- **Probes are not evidence artifacts.**
- **Project search walks environment worktrees.**
- **`env rm` leaves the Supervisor idling.**
- **Automatic ports can race.**
- **The dedicated proxy is best effort.**
- **Unbuilt declaration sections are refused.**
- **`sqlite-copy` copies the whole file.**
- **Seed shares setup's timeout and log.**
- **v3 has no `agent.run` with an environment.**

## Model selection (ADR 0019)

- **The last chat pick lives only as long as desktop run history.**
- **Auto adds up to two seconds to each Main chat message.**
- **The missing-key warning is untested in the app.**

## Studios (ADR 0035)

- **Agents cannot build, read or act on a Studio** (ADR 0045): the `studio` and `studio_action` tools were removed with the basic harness, and there is no CLI for Studios yet; Studios get their own agent mechanism later.
- **Bridge file writes record no document version.**
- **The macOS app does not show `projectFiles`.**
- **Action calls reach the page by polling.**
- **Runs do not record the Studio revision.**
- **Frame keys change when the server restarts.**
- **Browser coverage of the frame lives in the bridge smoke.**
- **Older ready revisions fall out of the Studio page.**
- **Nothing tests that Studio files are removed outside the write lock.**
- **Studio action polls without `host` share one legacy host.**
- **Studio store cleanups: string `status`, duplicated `content_type` and test helpers.**

## Task page parity with the macOS mock

- **Task steps show no agent, transcript or messages.** The mock puts the agent's avatar, an Open transcript button and the agents' messages on each step; the attempt API carries none of them.
- **No Discussion phases.** The macOS mock runs a phase as a Discussion (agents propose and challenge over rounds, then the coordinator decides); the server has no such phase kind, so the web shows only Workflow phases.
- **List rows show no agent avatars.** The Task summary carries no agents.

## Fixed-only Workflows (ADR 0084)

- **A Workflow run URL is `/workflows/:id` while the definition is `/workflows/library/:id`.** Runs now belong to Tasks, so the run URL names the wrong thing.
- **A Workflow's Tasks tab sees only each Task's latest phase.** The Task summary carries `currentProcessId` from the newest phase, so a Task whose earlier phase ran this Workflow drops off once a later phase runs another one; the list is also filtered client-side from the full Task list.

## Agent tools (audit, 2026-10-23)

- **A Workflow step cannot create a directory.**
- **A failed Workflow tells Main only which step failed.**
- **A dev rebuild breaks every Workflow script until restart.**

## File tools (ADR 0057)

- **Read records are in memory only; a restart makes every agent re-read before it edits.**
- **A change through `bash` (or the `files` commands) is not recorded, so the next `edit` of that file asks for a re-read.**
- **`StalePolicy` is fixed at its default (read required for edit and overwrite); there is no config key.**
- **A file with mixed line endings is matched byte for byte, so an LF `oldText` misses its CRLF lines.**

## Code verification (ADR 0058)

- **Checks are never run for the agent.** The runtime only names them; whether they ran and passed rests on the agent and the completion rule. No result is recorded or shown to the operator.
- **A change made through `bash` (a generator, `sed`, `git apply`) gets no reminder;** only `edit` and `write` are seen.
- **Detection covers Cargo, JavaScript packages, Python, Go, Make and just.** Gradle, Maven, .NET, Swift packages, CMake and CI files are not read; neither are linters configured without a script (ESLint, Prettier, Biome config files alone).
- **Instruction commands are taken whole from fenced blocks under a matching heading.** A block mixing setup and checks lists the setup too, and commands written only in prose are missed.

## Repository context (ADR 0059)

- **Symbols come from line-based extraction, not a parser.** A header split before the name, items generated by macros or decorators, and code after a brace inside a regex literal or an unusual string form are missed or misplaced. Languages beyond Rust, TypeScript/JavaScript, Python, Go and Swift get no symbols.
- **References are textual.** Every whole-word match counts, including same-named symbols of other types and words in comments or strings. There is no language server; rust-analyzer or typescript-language-server could answer definitions and references exactly where installed, at the cost of a long-lived process per workspace.
- **Outside a git repository only the folder's own `.gitignore` is read, without negations.**
- **git commands have no timeout,** so `repo status` on a very large or networked repository waits as long as git does.
- **Nothing reminds an agent to use the repo commands when it is reading file after file;** only the prompt line and the skills mention them.

## Background processes (ADR 0060)

- **A shell that drops its caller token and still signs as the operator starts an unconfined, unjudged process** (ADR 0061, 0063); see the residual entry under Agent runs.
- **A crashed server's leftovers are reaped only while their shell still runs;** a group whose leader already exited is not verified and keeps running.
- **Processes have no idle timeout and no UI;** only their lifetime, a stop, a reset, the kill switch or a server stop ends them, and the operator sees them only through `rushdino process`.
- **Output lives only in memory;** it is gone when the server stops, and nothing is traced as a span.
- **A delegate's process outlives its delegation** until its lifetime ends or the root conversation is reset.
- **The `&` hint reads the command's text:** a trailing `&` or `nohup` inside a script `bash` runs is not seen.

## Agent runs

- **An incomplete Workflow session is not resumed** (ADR 0093). It fails closed and tells the operator the session was not resumed. Resuming it from a durable transcript boundary, without replaying tool effects, is still open.

- **Some former tool actions have an HTTP route but no CLI command** (ADR 0045): Workflow nodes, attempts, events (`/api/workflows/:id/nodes`, `.../nodes/:node_id/attempts`, `.../events`), start, revise and delete; cron update; agent resume.
- **Project coordinators cannot ask the operator a question**: `request_user_input` is Main's alone under the basic harness.
- **Background sessions are read-only by instruction, not by tool** (ADR 0013): every kind holds `bash` and `read`, so only the danger detector and the fence stand before a file write; only their `rushdino` calls are held to reads (ADR 0064).
- **A background session reads every agent `GET`** (ADR 0013): Tasks, Workflows, cron jobs, Projects, agents and the processes it may see, beyond what its kind of UI action needs; a per-kind list of reading routes would narrow it.
- **A scheduled turn is never Main, even one the operator wrote** (ADR 0064): cron jobs do not record who created them, and any agent may create one, so every scheduled turn gets the agent tier. Recording the author would let an operator-written job run as Main.
- **Recall still reads the operator's general conversations for agents outside a Project** (ADR 0047, 0064): `session search`, and its `read`/`get` of a conversation it found, page through whole messages (tool results included) of general sessions that `session list|get` no longer show such an agent. Recall is the deliberate, labelled knowledge path, but the text is the same; narrowing recall to excerpts for agents other than Main would close it.
- **Without Seatbelt a Trial answers only plain `rushdino` calls** (ADR 0055): `bash` is blocked there, so a pipe or script that runs `rushdino` gets the `bash` fixture or "not available in a trial".
- **A Trial's CLI fixtures and call log sit in its writable home** (ADR 0055): the agent's shell can edit them and skew its own record; they could move outside the Trial home behind a broker.
- **The Trial shim links to whichever `rushdino` is installed** (ADR 0055): a CLI older than its trial mode still cannot reach the server from a Trial, but fails with a connection error instead of naming the unmatched command.
- **A process that can read `credentials.toml` can still sign as the operator** (ADR 0061, 0063): operator authentication is always on, so this needs the file: an agent's shell on a host where neither fence (Seatbelt, Landlock) applies (there every command that could read it first asks in chat), or any other process of the same user. Closing it needs the secret out of the user's reach, such as the system keychain or an operator socket outside the fence.
- **Same-origin injected script or access to browser localStorage can steal a browser session** (ADR 0063) for up to 30 days. Origin-scoped storage prevents automatic disclosure to other ports, not theft by code on the workspace origin or by a process reading browser storage. Rotating the API secret by hand (delete `api_secret` and restart) ends every session. There is no per-session revocation or sign-out yet.
- **Some agent routes read beyond the agent's Project** (ADR 0063): `GET /api/projects`, `/api/projects/:id` and `GET /api/agents` do not take the caller, so an agent in one Project can read another's Projects. Each should narrow to the caller's Project (ADR 0053).
- **The CLI route check reads paths, not bodies** (`cli_routes`): a command that sends fields its route refuses still passes, as `session spawn` did before it was removed.
- **`PATCH /api/config` keeps its validation and reloads in the route** (ADR 0053); only Main's key allowlist and the redaction live in the config domain (`config::agent_access`, ADR 0064).
- **An Environment Main creates is recorded as the operator's** (ADR 0064): the route passes the default owner, not the caller.
- **`rushdino start --foreground` leaves `RUSH_DINO_API_SECRET` in the server's environment** when it is set; only the `rushdino-server` binary removes it before starting threads.
- **Main writes `IDENTITY.md` and `SOUL.md` with `write`**, which skips the core-file size check; an oversized file is only cut in the prompt.
- **The web chat poll still returns the whole message history every second** while a run is active; add a `since` cursor or push updates.
- **The context budget reads only the static OpenAI and Anthropic catalog.** OpenRouter, OpenCode and Vercel models, whose catalogs carry a context window, fall back to the 272k cap (ADR 0040). The token estimate (characters / 4) also leaves out tool schemas.
- **agent-cli still hand-documents older CLI commands.**
- **The eval shows Dino over-asks and under-delivers in places.**
- **A streamed turn drops the text the model writes before a tool call.**

## Domain functions and adapters (ADR 0053)

Adapters that still hold rules; move each into the named domain function.

- **`routes/agents.rs` reads and writes agent definition and workspace files**, validates ids and file names and builds file records in the handler; move into `AgentManager`.
- **`routes/agent_view.rs` and `routes/agent_runtime_view.rs` query `project_pm` and assemble tool sections**; move into the agent crate next to `ProjectTeam` and the tool registry.
- **`routes/soul_memory.rs` checks core-file names and daily-memory dates and writes the files**; move into the `memory` module.
- **Legacy HTTP Run start still resolves Project names in its adapter.** Admission, provider/skill selection and relay rules now share the Run domain with catalog commands; moving name-or-ID selection into a common Project selector remains separate from the canonical-ID-only command contract.
- **SQL runs in handlers** in `routes/panels.rs`, `routes/metrics*.rs`, `routes/conversations.rs`, `routes/pinned_instructions.rs`, `routes/trials.rs` and `routes/agent_view.rs`; move each query into its store.
- **Catalog handlers query tables directly** (`commands/project.rs` `project.list`) instead of `project_store`.
- **Only Task and Run start/get/wait have migrated to the unified management contract** (ADR 0099). Config and skill management still use legacy CLI/domain outcomes; Run list/abort and other namespaces are not advertised as migrated.
- **Run admission has a conservative uncertain window** (ADR 0099). Reservation, enqueue and receipt completion are separate durable commits. An interrupted reservation returns unknown and never re-enqueues, but has no automatic reconciliation to an admitted Run.
- **Nested approval frames refuse managed mutations.** Their parent may discard child frames, so they cannot yet promise durable managed-command identity. Read operations and current domain authority remain unchanged.
- **Large no-task management results use the inline truncation marker.** They do not gain task-artifact ownership; Task list has no cursor paging yet.
- **`routes/library.rs` refreshes Documents and swallows the error in the handler**; move into `Library`.
- **The Telegram gateway (`crates/server/src/telegram/`) and the WebSocket handler (`ws.rs`) were audited only for authentication** (ADR 0063): the chat WebSocket sits behind the same middleware (signed, or a browser session on the web listener; a caller token gets `operator_only`), and the Telegram gateway has no local listener (it long-polls Telegram, which authenticates with the bot token, and admits only paired users). Their remaining domain rules were not reviewed beyond Telegram delivery and conversation provenance.

## Telegram

- **Live MTProto coexistence and peer delivery need operator credentials.** Local tests cover durable IDs, restart recovery, protocol acknowledgements and secret handling; controlled Telegram checks for private/group/topic delivery alongside Bot API polling await API ID/API Hash. The pinned sender initialization patch must be maintained until upstream offers outbound-only initialization (ADR 0092).

- **Legacy Bot API unconfirmed delivery has no per-message reconciliation control.** Settings → Channels exposes unconfirmed counts and the canonical reply remains in the conversation. There is no in-app action to mark an uncertain send as received or explicitly resend it; automatic recovery never guesses (ADR 0091). Optional MTProto recovers new MTProto-bound sends with durable random IDs; it cannot reconcile an earlier Bot API send.

- **Legacy Main turns may lack channel provenance.** Main has no stored Telegram source, chat binding or update for those turns, and conversation-level usage cannot be safely divided by channel. Recover only from an attributable historical database/export or operator-confirmed turn evidence; do not move all Main messages or infer a channel from text mentioning Telegram.

- **Telegram has no agent tool for orchestrating independent parallel conversations.** Private Telegram now has explicit progress updates and origin-linked Task/Workflow outcome delivery (ADR 0090); independent session orchestration remains unavailable.
- **A message sent mid-run can't steer the run.**

## Memory (ADR 0035)

- **A detected instruction over the pin budget is dropped without telling the user.**
- **Memory search still counts every Observation as unconsolidated.**
- **Memory search scores every Observation of the scope in Rust.**
- **No test covers how a teammate inside an Isolated Project sees global Memory** through `rushdino memory search`.
- **`knowledge_graph.auto_context` no longer does anything** (ADR 0051): facts are not injected; they reach agents through `rushdino knowledge search` and the recall hint.
- **"Library" survives in code, API, UI and tool names** (ADR 0052): the `library` module and tables, `/api/projects/:id/library`, the web Library view and the `projects/<id>/library` folder. Rename to Knowledge/Documents in one pass.
- **The recall hint matches words, not meaning**, and reads every memory file and active record on each turn; it misses paraphrases and grows with Memory.
- **Memory search matches Memory records by shared words in Rust**, reading every active record of the scope; no ranking by relevance or tier.
- **No E2E checks that a Project pin is timed by its message's `created_at`.**
- **Late-judgment checks in `pinned_detection` read `pinned_instructions.superseded_by`.**
- **A dream with no evaluator configured defers only through a path no E2E reaches.**
- **Skill, tool and user-preference Guidance has no recipient-specific delivery.** It is withheld from shared prompts; existing items remain in the journal. New and changed Guidance is limited to Main and Project targets until comprehension and measurement use the intended recipient's actual prompt and turns.
- **Named-agent and team Guidance is not measured against recipient turns.** Previously active items can still be delivered, but their comprehension and effect need durable recipient attribution before new or changed items can be approved.
- **Skill proposal evaluation is a developer-only pilot.** The handoff pilot uses explicit skill loading and limited outcome checks and needs real-model runs before its results can support a quality claim; reviewed proposals do not apply a candidate or open a pull request.
- **A comprehension answer that is not JSON counts as a misread.**
- **Dreams have no group stage (planned).**
- **Rejection memory keys on the claim key, not the Issue.**
- **"Root run" is approximated per user turn.**
- **Derived Memory reaches no system prompt, and no dream proposes an AGENTS.md edit.**
- **Library merges and splits are not proposed, and moves are only logged.**
- **Only Project agents' `write` and `edit` count as agent writes to the Library.**
- **The Isolated flag has no UI.**
- **Raising strips Project entities by model and a name check.**
- **Promotion reads only `add` and `attach`.**
- **The command detector is a cautious heuristic.**
- **Near-misses come from the scope's recent requests.**
- **A Telegram group member's message is attributed only by a unit test.**
- **A Verifier failure never reverts Guidance.**
- **An unanswered reply holds the measured checkpoint.**
- **"Newly admitted" means admitted within the observation window.**

## Providers and auth

- **Native provider forms and the legacy model picker still need migration to connection-only profiles and automatic Main routing (ADR 0038, 0081).** Profile-list decoding accepts the current server response; the remaining gap is the native editing and selection flow.
- **Codex subscription calls ignore the output cap.**
- **An OpenRouter denial is matched by elimination.**
- **OpenCode prices are a bundled snapshot.**
- **OpenCode routing was checked against mock servers only.**
- **OpenCode Gemini models are not offered.**
- **OpenRouter browser sign-in works only behind the Bun gateway.**
- **OpenRouter sign-in is outside `rushdino_auth::sign_in`.**

## Tests and tooling

- **Linux test runs never exercise Seatbelt (ADR 0062).** There, script Workflows, Task processes and environment services run on the unconfined test Supervisor; confinement itself is tested only on a Mac: `crates/supervisor/tests` (macOS only), the CLI `contained_process`, `process_sessions`, `execution_recovery`, `desktop_traces`, `script_worker`, `verified_checks` and `verification_settle` suites (which check `sandbox_unavailable` elsewhere), and `jev_shell::the_server_asks_when_jev_rates_a_command_risky` (ignored off macOS: without the fence every command asks and Jev is never consulted).
- **macOS-only server modules:** `antigravity_images`, `codex_images` and `dictation` drive macOS CLIs and are compiled only there.
- **As root, `machine_health` skips its unreadable-folder checks:** mode 000 does not stop root from reading, so the npm-cache `unreadable` state and the scan's unreadable count cannot be set up.

- **Several Telegram, desktop-trace and recovery tests are flaky under a full parallel run.**
- **`feat/dreaming` history needs a rewrite before release.**
- **`jev_memory` sets `TYPESAFE_ENDPOINT` on the test process.**
- **Untested: the streamed ReAct Project checkpoint flush, auto-pause inside a Trial home, the fence's deny-all fallback.**
- **Eval scenarios share one desktop conversation.**
- **`triages_bug_reports` grades a judgement the node makes.**
- **The window-chrome smoke is outside the gate.**

## Left in the dev snapshot

- **Commit `b983841f` holds unported macOS work: chat run lifecycle, narrow layouts and accessibility labels, Settings server connection, small UI hints.**

## Web workspace

- **The rail shell restyles shadcn sidebar slots** with `data-slot` selectors and `!important` in `web/src/styles/shell.css`, outside the component variants `@shadcn/lint` checks.
- **macOS and landing still draw the previous indigo design.** The web moved to the Design System palette, Inter/IBM Plex Mono and the 13/14 px scale; `Theme.swift` and `landing/app/globals.css` keep the old indigo tokens, type and radius until the macOS work resumes. The web's `data-platform="native"` block keeps the old surfaces and accent tint for native embeds, so those embeds mix them with the new inverse-pill primary and blue signal.
- **`shadcn/no-arbitrary-values` forces small departures from the Design System in `web/src/components/ui/`:** 12 px badges and chart axis labels (DS 11), 15 px command input (DS 16), `xs` buttons kept at 20 px, inset-ring hairlines, Tailwind `ease-out` instead of the DS curve, and no 32 px `lg` input or select.
- **Web screens are only partly re-laid out to the Mock.** Tokens and the shared components follow the Design System; screen layouts (Chat, Work, Workflows, Agents, Settings) still need porting from their Mock artboards.

- **Legacy tool logs lack outcome detail and are excluded from tool activity charts.**
- **Web has not ported the native Machine screen or all Telegram access controls.** Settings → Channels supports bot setup, account pairing and metrics; Home shows separate Telegram histories. Group allowlists and paired-user revocation still use native settings or the operator API.
- **Web Automations cannot edit or delete a cron job:** cron fields take no ranges, so "Weekdays" cannot be stored.
- **Web Brain saves are last-write-wins:** the soul-memory and skill routes take no version, and saving a skill resets its `metadata`, `license` and `compatibility` frontmatter.
- **The web Knowledge graph has no type groups, legend or 3D view:** facts carry no entity type. Only the selected entity and its neighbours are labelled; the rest show their name on hover.
- **Skills have no "Run evals" endpoint;** the web Skills tab shows eval status only.
- **Experiments have no verdicts and no web view of a Trial's diff or Apply;** the results poll every 2 s and each poll recomputes every Trial's diff summary.
- **Web Learning shows only the global dream scope,** and its pinned instructions are read-only.

## Typed Workflows

- **Legacy scheduled Workflow jobs need manual conversion.** Their graph ID and input do not identify a complete Task request, Project and approved Workflow. Already admitted runs can still recover; a new trigger requires a Task automation instead.

- **Web Workflow revision does not author graph topology or contracts.**
- **The web Workflow inspector omits the mock's phase lanes, live progress line, findings, Needs-you question and session activity;** the Workflow API does not expose them yet.
- **JSON contracts use a bounded subset of JSON Schema.**
- **Retired graph capabilities have no script replacement yet (ADR 0036).**
- **Spec criteria are not verified for script Workflows (ADR 0036).**
- **A script Workflow is admitted for a Project with no workspace path.**
- **A script outside a Task has no `rd.context.workflow`.**
- **Graph recovery is not isolated per Workflow.**
- **Required node inputs are not checked at create.**
- **The tier ceiling knows the caller only roughly.**
- **Schema 3 node issues the eval found, left to the v2/v3 removal (PR #334).**

## Project document visibility

- **Project documentation instructions still disagree.**

## Team visibility

- **Ordinary async inbox replies do not wake Main.**
- **Team Activity shows inbox exchanges only; isolated Workflow sessions appear in traces, not the feed.**
- **`agent.run` reports only the files its `write` and `edit` calls named** (ADR 0056); files its shell changed are missing from `changedFiles`.
- **An `agent.run` session's shell does not get its environment's variables** (ADR 0056): the `RUSHDINO_ENV_*` facts reach the agent in its prompt, and database variables not at all.

## Task processing

- **Workflow `spentUsd` covers retained spans only (ADR 0033).**
- **Tasks report no cost (ADR 0033).**
- **A Task waits as long as its script nodes may run.**
- **Script batches have no model-backed edit node.**
- **Planner-written scripts are checked only for what fails for certain.**
- **`max_planning_attempts` is not enforced.**
- **Long runtime homes can exceed macOS's Unix socket path limit.**
- **A Task planner test can fail under heavy load.**
- **Two workflow tests can fail in a full workspace run.**
- **CLI version probes can time out under concurrent browser load.**
- **The Task planner has no structured output.**
- **Task completion can rest on self-reports, and unrecoverable violations loop.**
- **Read-only Tasks can still write files.**
- **One schema slip fails an agent-session node.**
- **Verification phases cannot see earlier phase deliverables.**
- **A throwing final script validator still replans.**
- **Script Tasks cannot hand work to teammates.**
- **Resume after a planner failure leaves the old phase behind.**
- **Factory runs still require bounded handoffs.**
- **The PM planner writes its plan as free JSON.**
- **New task has no Context or Library attachments:** the Task draft has no field for them.
- **A waiting Task cannot be answered from its card:** input requests link to a session or run, not to a Task, so "Answer and resume" is not shown.
- **Task steps show no agent-to-agent messages or per-step Retry:** the server records neither.

## Server API

- **Legacy HTTP Run reads return 500 for unknown IDs.** Migrated catalog `run.get` and `run.wait` return a definite `not_found` failure; the remaining HTTP read adapters still expose the database lookup error.
- **Reading a project needs a provider.**

## Schema

- **Historical turn usage can name the engine default instead of the executed model.** New writes use the execution identity, and Context resolves breakdown from the request trace. Old usage rows have no trace/run foreign key, so safely backfilling their provider/model requires an explicit correlation strategy; do not infer it from the current model preference.

- **`trial_applies` has a writer and no reader.**

## Docs ahead of code

Decisions in `docs/adr/` that the code does not yet follow.

- **Dropped delegation futures do not always complete their child-run record.** The retained worktree remains available for recovery; cancellation needs a durable lifecycle owner to reconcile the run after an interrupted setup.

- **`manual` still routes an API request that names a profile but no model.** The run is forced to `auto`, so Jev routes it with a TypeSafe key set (models.md says manual means no routing). The web always sends a model.
- **Studio export/import and tool-scope widening are not built** (surfaces.md, ADR 0035).
- **Spans are not pinned to open Issues, and no LLM labels quality failures** (runtime-and-safety.md, ADR 0003).
- **Document versions: ADR 0022 says managed Git, ADR 0011 (proposed) and ADR 0035 say DB-backed.** Decide before building Library merges and splits.
- **`Theme.swift` says `raised`/`sunken` and `pink`** where DESIGN.md says `surfaceRaised`/`surfaceSunken` and `rose`.
- **`rushdino configure --help` omits `vercel`** although the provider parser accepts it.

- **Gateway catalogs do not report exact reasoning-effort ranges.** OpenRouter, Vercel and OpenCode currently expose a reasoning flag but no verified per-model effort enum. Their chat picker uses the provider default rather than guessing levels; add validated transport-specific metadata before offering overrides. Explicit thinking-off is not yet exposed in the chat picker because the existing unified Off value omits the OpenAI effort parameter rather than sending `none`.

- **Context inspection is text-only and bounded.** Per-call snapshots omit media and keep at most 256 KiB of redacted text; truncated sections are labelled. Historical traces without snapshots retain only their short input excerpt. Provider-specific wire formatting is outside this view.
- **The Knowledge extraction queue has no size limit.** A prolonged provider outage can accumulate pending messages. After eight failed attempts items remain quarantined in the queue and need manual repair; no interface currently surfaces or requeues them.


## Automatic release updates

- **Private releases need authenticated Unix installation and updater support.** The Windows installer uses GitHub authentication, but the managed CLI updater and Unix installer still use anonymous release requests. Private repository releases require manual authenticated downloads there.

- **Release downloads have no independent publisher signature.** HTTPS GitHub metadata/checksum files and SHA-256 provide integrity under the GitHub publishing trust boundary; pinned-key signing and key rotation remain to be provisioned.
- **Interrupted installation journals require operator repair.** The managed launcher pauses rather than restoring an ambiguously activated database. After activation, automatic rollback is deliberately refused to preserve new work and external effects.
- **Update checks do not persist conditional HTTP cache validators.** Six-hour polling, jitter and retry backoff limit requests; ETag/Last-Modified caching remains unimplemented.
- **Native macOS app bundles and package-manager installs use their own update channels.** The managed CLI service updater does not replace these layouts. Cross-platform release execution still needs validation on each release runner.

## Windows

- **Native Windows service installation and execution parity.** Native x64 CLI/server, filesystem adapter, installer and user-login Scheduled Task are implemented. Windows CI has verified filesystem/ACL contracts and foreground start/stop/restart. Scheduled Task lifecycle and installer replacement under a running executable still need Windows-host validation. Confined process/script execution, Seatbelt-dependent providers, whole-disk scanning, cache cleanup and automatic native updates remain unavailable. WSL2 retains Linux execution limitations.

- Approval recovery can retain multiple request roots after repeated restarts. Trace reads use an unambiguous terminal runtime record to stop stale root status/timers; raw historical attempts remain separate.
