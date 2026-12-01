---
title: "Tech debt"
---

Gaps shipped on purpose in the core (chat with a team: conversations, the agent runtime, providers, safety, tracing, Memory, Dreaming and the operator's app), one line each. A Space tracks its own. Delete an entry when it is fixed; add the reason and the way to close it in the commit or issue that records it.

Order of work: the core first, following the adopted list in [Fast local chat](architecture.md#fast-local-chat).

## Platform and Spaces

- **Dream tables keep a constant `scope='global'` column and `DreamScope` has one variant; dropping the column needs a table rebuild.**

## Shell safety

- **An agent's shell inherits the server's environment** apart from the API secret, so shell and git startup files can change what a command does.
- **Shared temp serialization covers agent shells in one runtime home only**; Background processes, separate runtime homes and external programs can still race those writes, and a shell script can still wait cyclically for another shell's effects while holding temp. Extending coordination needs those execution owners in the same scope, plus a declared dependency model or isolated temp filesystems, without deadlocking shells that start and wait for them.

- **A crash after an approval is claimed but before its shell launch is durable can lose that continuation.** A single unchanged claimed snapshot now settles as outcome unknown; closing the execution window needs an atomic execution intent and approval-claim handoff. Merged snapshots with multiple claimed approvals remain conservative. Pending and answered-but-unclaimed approvals remain recoverable.

- **Reviewer evidence is bounded and tool-free.** Unknown script contents or missing authorization cannot be investigated by the reviewer; they fail closed. The direct operator's immutable reference window is bounded and may not contain an earlier target proposal; legacy or delegated runs may have none. Missing scope requires a concrete operator decision or clarification rather than promoting historical messages into authority. Adding read-only inspection requires a separately confined review session and evaluation before enabling it.

- **Shell confinement cannot exclude same-user filesystem races.** A separate filesystem or OS-principal boundary is needed to prevent another local process from swapping protected paths after launch checks.

- **The Jev risk bars and risk-tiered reviewer thresholds rest on a small sample.** Routine-work and sensitive-action thresholds are product policy choices, not calibrated guarantees. Expand the real reviewer evaluation beyond its targeted cleanup, authorization, scope, injection and hidden-effect cases before claiming broader calibration.
- **When Jev is enabled, commands outside the read-only fast path wait up to two seconds and are sent, redacted, to TypeSafe.**
- **The shell danger detector is a heuristic.** With Jev disabled, Standard relies on it to choose human approval; Auto Review adds independent Jev review only after a command reaches the approval gate.
- **The fence does not stop reading secrets outside the runtime home, network egress, or deletes inside the workspace.**
- **On macOS the fence depends on `sandbox-exec`, which Apple marks deprecated.**
- **The Landlock fence lists split folders when a command starts**: an entry created later directly in the runtime home or one of its ancestors (or a temp root that holds the runtime home) is closed to a running command or Background process, and a command whose workspace is the runtime home (Main) cannot create new files directly in it. Mount namespaces would lift this where unprivileged user namespaces are allowed.
- **The Landlock fence does not cover `chmod`, `chown`, timestamps or extended attributes, nor listing:** a command can change the mode of the runtime's database or a file outside its roots.
- **On Linux a package cache that does not exist yet cannot be created inside the fence;** Seatbelt allows creating a listed cache.
- **Linux before 6.2 (Landlock ABI below 3) has no fence,** so every command there asks unless it reads no file contents.
- **Package caches outside `HOME_CACHES` fail on their first write.**
- **SwiftPM fails inside the fence**
- **`bash_sandbox` writes to the real home.**

## File tools

- **Read records are in memory only; a restart makes every agent re-read before it edits.**
- **A change through `bash` is not recorded, so the next `edit` of that file asks for a re-read.**
- **`StalePolicy` is fixed at its default (read required for edit and overwrite); there is no config key.**
- **A file with mixed line endings is matched byte for byte, so an LF `oldText` misses its CRLF lines.**

## Background processes

- **A crashed server's leftovers are reaped only while their shell still runs;** a group whose leader already exited is not verified and keeps running.
- **Processes have no idle timeout;** only their lifetime, a stop, a reset or a server stop ends them, and the operator sees them only through `rushdino process`.
- **Output lives only in memory;** it is gone when the server stops, and nothing is traced as a span.
- **A delegate's process outlives its delegation** until its lifetime ends or the root conversation is reset.
- **The `&` hint reads the command's text:** a trailing `&` or `nohup` inside a script `bash` runs is not seen.

## Agent runs

- **Failures carry no shared code that says whether retrying can help**: refusal codes exist, but the server, CLI and desktop app do not share one retryable-or-not list.
- **The static prompt layers use the default Anthropic cache lifetime**; the one-hour lifetime is unmeasured.
- **Background sessions are read-only by instruction, not by tool**: every kind holds `bash` and `read` (with no in-process backend or Space tools and no HTTP credentials), so only the danger detector and the fence stand before a file write in `bash`.
- **A process that can read `credentials.toml` can still sign as the operator**: operator authentication is always on, so this needs the file: an agent's shell on a host where neither fence (Seatbelt, Landlock) applies (there every command that could read it first asks in chat), or any other process of the same user. A shell that does this starts Background processes unconfined and unjudged. Closing it needs the secret out of the user's reach, such as the system keychain or an operator socket outside the fence.
- **The CLI route check reads paths, not bodies** (`cli_routes`): a command that sends fields its route refuses still passes.
- **`PATCH /api/config` keeps its validation and reloads in the route** (`crates/server/src/routes/config.rs`) instead of a config domain function.
- **SSE checks watermarks per subscriber every 250 ms**. It avoids transcript reads and client polling while connected, but multiplies metadata checks with open clients. Measure this bounded implementation before adding shared commit notifications.
- **The context budget reads only the static OpenAI and Anthropic catalog.** OpenRouter, OpenCode and Vercel models, whose catalogs carry a context window, fall back to the 272k cap. The token estimate (characters / 4) also leaves out tool schemas.
- **Long runtime homes can exceed macOS's Unix socket path limit.**
- **Approval recovery can retain multiple request roots after repeated restarts.** Trace reads use an unambiguous terminal runtime record to stop stale root status/timers; raw historical attempts remain separate.

## Domain functions and adapters

Adapters that still hold rules; move each into the named domain function.

- **`routes/agents.rs` reads and writes workspace files**, validates ids and file names and builds file records in the handler; move into `AgentManager`.
- **SQL runs in handlers** in `routes/metrics*.rs`; move each query into its store.
- **Only Run start/get/wait have migrated to the unified management contract**. Config and skill management still use legacy CLI/domain outcomes; Run list/abort and other namespaces are not advertised as migrated.
- **Run admission has a conservative uncertain window**. Reservation, enqueue and receipt completion are separate durable commits. An interrupted reservation returns unknown and never re-enqueues, but has no automatic reconciliation to an admitted Run.
- **Nested approval frames refuse managed mutations.** Their parent may discard child frames, so they cannot yet promise durable managed-command identity. Read operations and current domain authority remain unchanged.

## Memory read on every chat turn

- **A detected instruction over the pin budget is dropped without telling the user.**
- **The recall hint matches words, not meaning**, and reads every active record in the turn's scopes on each turn; it misses paraphrases and grows with Memory.
- **Memory search lost model ranking.** Memory files were ranked by Jev; records are ranked by shared words only, like the recall hint.

## Providers and auth

- **The Anthropic Messages transport's API-key JSON chat keeps its 300-second total timeout.** Only OpenCode's Claude routes use it now; OAuth chat collects the streaming path with semantic first-content/idle deadlines, and migrating the API-key path remains separate.
- **Codex subscription calls ignore the output cap.**
- **An OpenRouter denial is matched by elimination.**
- **OpenCode prices are a bundled snapshot.**
- **OpenCode routing was checked against mock servers only.**
- **OpenCode Gemini models are not offered.**
- **OpenRouter sign-in is outside `rushdino_auth::sign_in`.**

## Tests and tooling

- **Linux test runs never exercise Seatbelt.** Confinement itself is tested only on a Mac, and `jev_shell::the_server_asks_when_jev_rates_a_command_risky` is ignored off macOS: without the fence every command asks and Jev is never consulted.
- **Untested: the fence's deny-all fallback.**
- **Eval scenarios share one desktop conversation.**
- **Fixture approvals in real-model evals recognize exact commands only.** A safe compound shell form outside a scenario's allowlist remains pending and counts as incomplete; the harness does not simulate a general shell-policy reviewer. Multi-turn scenarios stop there rather than queueing behind the approval.

## Desktop app

- **The chat renders every message of the conversation**; the list is not windowed.
- **Not built on the desktop yet:** dictation in the composer, Office page tabs in Build's session panel, and syntax colours in Build's file view.
- **Context inspection is text-only and bounded.** Per-call snapshots omit media and keep at most 256 KiB of redacted text; truncated sections are labelled. Historical traces without snapshots retain only their short input excerpt. Provider-specific wire formatting is outside this view.
- **Legacy tool logs lack outcome detail and are excluded from tool activity charts.**
- **`gpui_component` menus miss DESIGN.md:** the `PopupMenu` surface behind dropdown and context menus (and the Select and field dropdown lists) takes no caller style, so it keeps the shared `sm` radius and the crate's popover shadow instead of `lg` + `shadowFloat`. Plain menu rows are a fixed 26px (not 32px); only `PopupMenuItem::element` rows take a minimum height. Row corners (`sm` 6px) already match. Closing it needs a RushDino menu primitive or an upstream knob. Popovers and the hand-built menus (Board filter, Design files, Office slash menu) follow DESIGN.md.
- **Disabled buttons still use `gpui_component`'s faded palette instead of fading whole to 45%.** The crate replays caller style in the disabled state, so it is fixable, but the shared button helpers take only an id: they know neither the theme colours of their variant nor the disabled flag, which callers set afterwards. Closing it needs button helpers that take both. Switches and checkboxes hard-code their disabled fade inside the crate. Fields and selects (`field_disabled`) and segmented controls do follow.
- **Labelled `sm` buttons draw their icon at 12px, not 14px:** the crate sizes only the `.icon()` slot to the button size. Passing the icon as a child at 14px works but is not adopted yet.
- **No default-tier (28px, 13px text) button yet:** the crate's `.label()` text comes in 12, 14 and 16px only, so every labelled button is `sm`, and a field that shares a row with buttons uses the `sm` field (`field_control_sm`). A 13px label passed as a child on a 28px button works but is not adopted yet.
- **`gpui_component` hard-codes some motion outside the theme:** notifications (400ms) and tab indicators (200ms ease-in-out). The app uses neither yet; springs (checkbox tick, switch) settle a few ms past their 150ms response.
- **Dialogs keep `gpui_component`'s own shadow and a 1px `border` ring:** the surface takes caller style (it now paints `surfaceRaised`), but the shadow is fixed in the crate, so dialogs do not use `shadowFloat`.

## Server API

- **Legacy HTTP Run reads return 500 for unknown IDs.** Migrated catalog `run.get` and `run.wait` return a definite `not_found` failure; the remaining HTTP read adapters still expose the database lookup error.

## Schema

- **Historical turn usage can name the engine default instead of the executed model.** New writes use the execution identity, and Context resolves breakdown from the request trace. Old usage rows have no trace/run foreign key, so safely backfilling their provider/model requires an explicit correlation strategy; do not infer it from the current model preference.

## Docs ahead of code

Rules on the feature pages that the code does not yet follow.

- **Live Railway container Landlock probe.** `deploy/railway/` provides the container image, Tailscale `userspace-networking` entrypoint, `/data` volume layout and optional Litestream replication, but Landlock ABI 3 behavior has not yet been verified on a live Railway deployment.

## Automatic release updates

- **An update does not wait for Background processes**: the idle check reads agent runs and dreams only, so replacing the backend stops a running process.
- **Inline update staging/application suspends managed watchdog probes.** The health-recovery time bounds exclude these serialized operations; independent probing needs to preserve update ownership and rollback safety.
- **Releases must stay public.** The managed CLI updater and the Unix installer read GitHub releases anonymously; a private repository makes every check fail with 404. The Windows installer alone authenticates.
- **No repair command for a paused install.** `updates retry` refuses while `installing.json` exists, so the operator removes the journal and restores backups by hand, even in the `validating` phase where restoring automatically would be safe.
- **Activation allows 45 seconds.** A new backend slower than that to report healthy is recorded as failed and pauses the service at its next start.
- **Idle retries do the heavy preflight first.** While work is active, each automatic attempt (about every minute) hashes the candidate, copies the database and runs the candidate's migrations before asking the server whether it is idle.
- **The launcher does not update itself.** It keeps running the updater and watchdog code it started with until the service restarts; the CLI contract it calls (`updates probe`, `updates validate-server`, `/api/version/prepare`) must stay compatible.
- **A crashing backend is not budgeted.** A non-zero exit ends the launcher, and systemd or launchd restart it with a fresh restart budget.
- **No update surface in the desktop app.** Available versions, a recorded failure and a paused install show only in `rushdino updates status` and the logs; skip and `[CRITICAL]` exist only in the API.
- **A pinned version is not held.** After a manual pin or downgrade, the managed service's automatic mode installs the newest stable again.
- **A release is public before its install check.** `verify-windows-install` runs after publication, and automatic updates reach every managed install within about six hours.

- **Release downloads have no independent publisher signature.** HTTPS GitHub metadata/checksum files and SHA-256 provide integrity under the GitHub publishing trust boundary; pinned-key signing and key rotation remain to be provisioned.
- **Interrupted installation journals require operator repair.** The managed launcher pauses rather than restoring an ambiguously activated database. After activation, automatic rollback is deliberately refused to preserve new work and external effects.
- **Update checks do not persist conditional HTTP cache validators.** Six-hour polling, jitter and retry backoff limit requests; ETag/Last-Modified caching remains unimplemented.
