# Tech debt

Gaps shipped on purpose in the core (chat with a team: conversations, the agent runtime, providers, safety, tracing, Memory, Dreaming and the operator's app), one line each. Modules removed under ADR 0102 have no entries; a Space that brings one back tracks its own. Delete an entry when it is fixed; add the reason and the way to close it in the commit or issue that records it. Earlier detail is in `git log -p docs/tech-debt.md`.

Order of work: the core first, following the adopted list in [ADR 0101](adr/direction.md).

## Platform and Spaces (ADR 0102)

- **Dream tables keep a constant `scope='global'` column and `DreamScope` has one variant; dropping the column needs a table rebuild.**
- **The operator cannot open a direct chat with a teammate.** `/api/chat` reaches Main only, and only Main starts a turn (ADR 0064).
- **Bundled prompts and skills still teach the earlier shape:** Main as the one voice and a system-wide security mode (`team-coordination`, `agent-generator` and `agent-cli` skills; `system_prompt.rs`).

## Shell safety (ADR 0017, 0018)

- **The reviewer's Jev instructions still describe `host_record_facts`, which nothing supplies any more.** Rewording them needs a reviewer eval run.
- **The reviewer eval was not rerun after the action-reference question and literal deletion-ID comparison were removed.** It needs a copied home with a TypeSafe key (`crates/server/tests/eval/reviewer.rs`).
- **An agent's shell inherits the server's environment** apart from the API secret (ADR 0101), so shell and git startup files can change what a command does.
- **Shared temp serialization covers agent shells in one runtime home only** (ADR 0093); Background processes, separate runtime homes and external programs can still race those writes. Extending coordination requires those execution owners to join the same scope without deadlocking shells that start and wait for them.
- **Shell scripts can still wait cyclically for another shell's effects while holding temp.** Literal run waits use the non-shell path and blocking agent HTTP waits are refused; arbitrary polling or file-based dependencies need a declared dependency model or isolated temp filesystems before they can be detected safely (ADR 0093).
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
- **The Landlock fence lists split folders when a command starts** (ADR 0018): an entry created later directly in the runtime home or one of its ancestors (or a temp root that holds the runtime home) is closed to a running command or Background process, and a command whose workspace is the runtime home (Main) cannot create new files directly in it. Mount namespaces would lift this where unprivileged user namespaces are allowed.
- **The Landlock fence does not cover `chmod`, `chown`, timestamps or extended attributes, nor listing:** a command can change the mode of the runtime's database or a file outside its roots.
- **On Linux a package cache that does not exist yet cannot be created inside the fence;** Seatbelt allows creating a listed cache.
- **Linux before 6.2 (Landlock ABI below 3) has no fence,** so every command there asks unless it reads no file contents.
- **Only `/healthz` and the macOS Settings show the shell fence;** the web Settings does not show which fence applies (`shell_fence`) or that every command asks without one.
- **Package caches outside `HOME_CACHES` fail on their first write.**
- **SwiftPM fails inside the fence**
- **`bash_sandbox` writes to the real home.**

## Model selection (ADR 0081)

- **`model_selection = "auto"` is disabled, not removed** (ADR 0081, 0101): a saved `auto` runs as `manual` and no longer turns Jev on, but the setting, the `configure --model-selection` flag, the TypeSafe-key check, `chat_model_choice` and the Jev routing code behind them remain.

## File tools (ADR 0057)

- **Read records are in memory only; a restart makes every agent re-read before it edits.**
- **A change through `bash` is not recorded, so the next `edit` of that file asks for a re-read.**
- **`StalePolicy` is fixed at its default (read required for edit and overwrite); there is no config key.**
- **A file with mixed line endings is matched byte for byte, so an LF `oldText` misses its CRLF lines.**

## Background processes (ADR 0060)

- **A shell that drops its caller token and still signs as the operator starts an unconfined, unjudged process** (ADR 0061, 0063); see the residual entry under Agent runs.
- **A crashed server's leftovers are reaped only while their shell still runs;** a group whose leader already exited is not verified and keeps running.
- **Processes have no idle timeout;** only their lifetime, a stop, a reset or a server stop ends them, and the operator sees them only through `rushdino process`.
- **Output lives only in memory;** it is gone when the server stops, and nothing is traced as a span.
- **A delegate's process outlives its delegation** until its lifetime ends or the root conversation is reset.
- **The `&` hint reads the command's text:** a trailing `&` or `nohup` inside a script `bash` runs is not seen.

## Agent runs

- **A backend that is alive but unresponsive is not restarted** (ADR 0101): the managed launcher only notices an exit; `/healthz` is probed only during an update.
- **A stalled model stream waits out one 120-second read timeout** (ADR 0101), with no shorter limit for a missing first token.
- **An answer cut off at the output limit is not continued** (ADR 0101).
- **A message sent mid-run can't steer the run** (ADR 0101): it waits for the run to end.
- **Failures carry no shared code that says whether retrying can help** (ADR 0101): refusal codes exist, but the server, CLI and web do not share one retryable-or-not list.
- **The static prompt layers use the default Anthropic cache lifetime** (ADR 0101); the one-hour lifetime is unmeasured.
- **Background sessions are read-only by instruction, not by tool** (ADR 0013): every kind holds `bash` and `read`, so only the danger detector and the fence stand before a file write; only their `rushdino` calls are held to reads (ADR 0064).
- **A background session reads every agent `GET`** (ADR 0013): agents and the processes it may see, beyond what its kind of UI action needs; a per-kind list of reading routes would narrow it.
- **A process that can read `credentials.toml` can still sign as the operator** (ADR 0061, 0063): operator authentication is always on, so this needs the file: an agent's shell on a host where neither fence (Seatbelt, Landlock) applies (there every command that could read it first asks in chat), or any other process of the same user. Closing it needs the secret out of the user's reach, such as the system keychain or an operator socket outside the fence.
- **Same-origin injected script or access to browser localStorage can steal a browser session** (ADR 0063) for up to 30 days. Origin-scoped storage prevents automatic disclosure to other ports, not theft by code on the workspace origin or by a process reading browser storage. Rotating the API secret by hand (delete `api_secret` and restart) ends every session. There is no per-session revocation or sign-out yet.
- **The CLI route check reads paths, not bodies** (`cli_routes`): a command that sends fields its route refuses still passes, as `session spawn` did before it was removed.
- **`PATCH /api/config` keeps its validation and reloads in the route** (ADR 0053); only Main's key allowlist and the redaction live in the config domain (`config::agent_access`, ADR 0064).
- **`rushdino start --foreground` leaves `RUSH_DINO_API_SECRET` in the server's environment** when it is set; only the `rushdino-server` binary removes it before starting threads.
- **Main writes `IDENTITY.md` and `SOUL.md` with `write`**, which skips the core-file size check; an oversized file is only cut in the prompt.
- **SSE checks watermarks per subscriber every 250 ms** (ADR 0031). It avoids transcript reads and client polling while connected, but multiplies metadata checks with open clients. Measure this bounded implementation before adding shared commit notifications.
- **The context budget reads only the static OpenAI and Anthropic catalog.** OpenRouter, OpenCode and Vercel models, whose catalogs carry a context window, fall back to the 272k cap (ADR 0040). The token estimate (characters / 4) also leaves out tool schemas.
- **agent-cli still hand-documents older CLI commands.**
- **The eval shows Dino over-asks and under-delivers in places.**
- **Ordinary async inbox replies do not wake Main.**
- **Long runtime homes can exceed macOS's Unix socket path limit.**
- **Approval recovery can retain multiple request roots after repeated restarts.** Trace reads use an unambiguous terminal runtime record to stop stale root status/timers; raw historical attempts remain separate.

## Domain functions and adapters (ADR 0053)

Adapters that still hold rules; move each into the named domain function.

- **`routes/agents.rs` reads and writes agent definition and workspace files**, validates ids and file names and builds file records in the handler; move into `AgentManager`.
- **`routes/soul_memory.rs` checks core-file names and daily-memory dates and writes the files**; move into the `memory` module.
- **SQL runs in handlers** in `routes/metrics*.rs`, `routes/conversations.rs`, `routes/pinned_instructions.rs` and `routes/agent_view.rs`; move each query into its store.
- **Only Run start/get/wait have migrated to the unified management contract** (ADR 0099). Config and skill management still use legacy CLI/domain outcomes; Run list/abort and other namespaces are not advertised as migrated.
- **Run admission has a conservative uncertain window** (ADR 0099). Reservation, enqueue and receipt completion are separate durable commits. An interrupted reservation returns unknown and never re-enqueues, but has no automatic reconciliation to an admitted Run.
- **Nested approval frames refuse managed mutations.** Their parent may discard child frames, so they cannot yet promise durable managed-command identity. Read operations and current domain authority remain unchanged.

## Memory read on every chat turn

- **A detected instruction over the pin budget is dropped without telling the user.**
- **The recall hint matches words, not meaning**, and reads every memory file and active record on each turn; it misses paraphrases and grows with Memory.

## Providers and auth

- **Codex subscription calls ignore the output cap.**
- **An OpenRouter denial is matched by elimination.**
- **OpenCode prices are a bundled snapshot.**
- **OpenCode routing was checked against mock servers only.**
- **OpenCode Gemini models are not offered.**
- **OpenRouter browser sign-in works only behind the Bun gateway.**
- **OpenRouter sign-in is outside `rushdino_auth::sign_in`.**

## Tests and tooling

- **Linux test runs never exercise Seatbelt.** Confinement itself is tested only on a Mac, and `jev_shell::the_server_asks_when_jev_rates_a_command_risky` is ignored off macOS: without the fence every command asks and Jev is never consulted.
- **Untested: the fence's deny-all fallback.**
- **Eval scenarios share one desktop conversation.**
- **Fixture approvals in real-model evals recognize exact commands only.** A safe compound shell form outside a scenario's allowlist remains pending and counts as incomplete; the harness does not simulate a general shell-policy reviewer. Multi-turn scenarios stop there rather than queueing behind the approval.

## Web app

- **The chat renders every message of the conversation** (ADR 0101); the list is not windowed.
- **The rail shell restyles shadcn sidebar slots** with `data-slot` selectors and `!important` in `web/src/styles/shell.css`, outside the component variants `@shadcn/lint` checks.
- **macOS and landing still draw the previous indigo design.** The web moved to the Design System palette, Inter/IBM Plex Mono and the 13/14 px scale; `Theme.swift` and `landing/app/globals.css` keep the old indigo tokens, type and radius until the macOS work resumes. The web's `data-platform="native"` block keeps the old surfaces and accent tint for native embeds, so those embeds mix them with the new inverse-pill primary and blue signal.
- **`shadcn/no-arbitrary-values` forces small departures from the Design System in `web/src/components/ui/`:** 12 px badges and chart axis labels (DS 11), 15 px command input (DS 16), `xs` buttons kept at 20 px, inset-ring hairlines, Tailwind `ease-out` instead of the DS curve, and no 32 px `lg` input or select.
- **Web screens are only partly re-laid out to the Mock.** Tokens and the shared components follow the Design System; screen layouts (Chat, Agents, Settings) still need porting from their Mock artboards.
- **Legacy tool logs lack outcome detail and are excluded from tool activity charts.**
- **Web Brain saves are last-write-wins:** the soul-memory and skill routes take no version, and saving a skill resets its `metadata`, `license` and `compatibility` frontmatter.

## Server API

- **Legacy HTTP Run reads return 500 for unknown IDs.** Migrated catalog `run.get` and `run.wait` return a definite `not_found` failure; the remaining HTTP read adapters still expose the database lookup error.

## Schema

- **Historical turn usage can name the engine default instead of the executed model.** New writes use the execution identity, and Context resolves breakdown from the request trace. Old usage rows have no trace/run foreign key, so safely backfilling their provider/model requires an explicit correlation strategy; do not infer it from the current model preference.

## Docs ahead of code

Decisions in `docs/adr/` that the code does not yet follow.

- **Dropped delegation futures do not always complete their child-run record.** Cancellation needs a durable lifecycle owner to reconcile the run after an interrupted setup.

- **`manual` still routes an API request that names a profile but no model.** The run is forced to `auto`, so Jev routes it with a TypeSafe key set. Explicit chat choices send a model; Auto omits overrides.
- **`rushdino configure --help` omits `vercel`** although the provider parser accepts it.

- **Context inspection is text-only and bounded.** Per-call snapshots omit media and keep at most 256 KiB of redacted text; truncated sections are labelled. Historical traces without snapshots retain only their short input excerpt. Provider-specific wire formatting is outside this view.

## Automatic release updates

- **Private releases need authenticated Unix installation and updater support.** The Windows installer uses GitHub authentication, but the managed CLI updater and Unix installer still use anonymous release requests. Private repository releases require manual authenticated downloads there.

- **Release downloads have no independent publisher signature.** HTTPS GitHub metadata/checksum files and SHA-256 provide integrity under the GitHub publishing trust boundary; pinned-key signing and key rotation remain to be provisioned.
- **Interrupted installation journals require operator repair.** The managed launcher pauses rather than restoring an ambiguously activated database. After activation, automatic rollback is deliberately refused to preserve new work and external effects.
- **Update checks do not persist conditional HTTP cache validators.** Six-hour polling, jitter and retry backoff limit requests; ETag/Last-Modified caching remains unimplemented.
