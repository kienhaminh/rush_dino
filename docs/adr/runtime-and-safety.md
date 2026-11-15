# Runtime, execution and safety

Agents act through the `rushdino` command catalog and their ordinary tools, with authority taken from the run's context and never from model arguments. Nobody approves ordinary tool calls; instead Jev rates every shell command that is not plainly read-only, the user answers only for a risky one, and the operating system fences where a shell can write. Coding is done by RushDino's own agent; no external coding tool runs. There are no spend or token budgets: runaway work is stopped by per-run cancellation, auto-pause and execution limits. Every step is traced as a span in the local database, which quality control and self-improvement read directly.

## Tracing uses a local span store (ADR 0003)

- Every unit of work is a tree of spans in the local SQLite database: user request, Main routing, teammate selection, or delegation, and each LLM and tool call, with tokens, latency, cost, error and truncated input and output.
- Quality control, bottleneck detection and self-improvement query this store directly, so it stays local and queryable, not an export.
- Turn-latency diagnostics use payload-free process logs rather than more SQLite writes. Every instrumented step is measured, without sampling: steps taking at least 25 ms log immediately at INFO, and an admission/execution scope lasting at least 25 ms or dropped before completion emits its full aggregate at INFO. Faster completed scopes emit aggregates only at DEBUG, avoiding JSON serialization and log writes at the normal INFO level. Task-local collectors need no shared lock; stages cannot cross task/scope boundaries. Immutable scope identity stays separate from mutable counters. Contiguous counter storage trades shifting on first-seen labels for fewer small allocations; storage grows with distinct static label pairs, not sample count. Aggregates preserve the nested JSON shape without rebuilding maps. Selected hot-path SQLx operations separate pool acquisition, transaction BEGIN, body/execute and COMMIT; processing stages distinguish preparation, provider work and finalization. These are elapsed times, including scheduler and SQLite-worker waits, not SQLite CPU measurements. Nested stages overlap; spawned tasks need their own scope and are not implicitly attributed to the parent.
- Metrics Overview counts LLM calls, tokens and estimated model cost from these same spans and purpose rollups as Breakdown/Compare, never from the end-of-turn usage ledger. A turn may make several calls or stop before writing that ledger. Retained boundary-day spans take precedence over daily rollups; the two sources are not added together. Model cost is the recorded estimate, including subscription calls, not an invoice charge. Mean call latency uses detailed durations only; rollup percentiles cannot supply a mean. First-token timing comes from the provider response of each call and is stored as optional `ttftMs` trace metadata. Only nonnegative measurements count (including zero); missing values stay unavailable. Daily purpose rollups retain its sum and measurement count so the mean stays weighted after retention. OpenAI Responses and Codex measure from request dispatch to the first nonempty text or refusal delta, including connection and header wait; metadata and tool-only responses do not invent a first-text measurement.
- Retention: detailed spans for 30 days by default; daily aggregates kept indefinitely. Detailed trace views cover retained spans only; Metrics also reads persisted daily aggregates.
- Structural failures are classified by rules.
- Runs are scored by an independent Verifier, never the executor, against their criteria.

Why: self-improvement needs parent/child structure across Main, teammates and node attempts, held locally. An OpenTelemetry export to Langfuse or Phoenix as the primary store breaks local-first operation (it may come later as an optional exporter); stitching separate tool and usage logs at read time has no tree structure.

## Agents compose documented commands; Jev selects bounded next steps (ADR 0006, 0016, 0033)

Status: no agent has the `command` tool any more; agents reach the catalog through the CLI (ADR 0045), which runs an agent's call as that agent's principal, and Jev is off by default (ADR 0044).

- **One catalog, several adapters.** The CLI and the HTTP command API share one versioned catalog and one admission path. Validation, authorization, transitions and receipts live in shared domain operations; adapters add no rules. Help, discovery and Jev candidate descriptions derive from the contract, and schema and documentation ship together. A description never grants permission. Dedicated model tools stay only where the interaction justifies them.
- **Command scopes.** Each command has one owning namespace and the identity `<scope>.<action>`, the same in CLI, structured calls and traces. The catalog keeps only `catalog`, `system`, `machine` and `run` commands (10 commands); the `exec`, `execution`, `files`, `artifact` and `project` namespaces were deleted with Projects. The CLI neither advertises nor accepts their retired `--task-id` binding; incoming top-level `taskId` remains explicitly refused, and its value remains part of journal/checkpoint identity checks. A namespace is a discovery category, not a grant: each command declares its effects, capabilities and resource selectors, and the runtime checks every target. The contract field describing who may run a command is `authority`.
- **Authority comes from context.** Caller, conversation, run and capabilities derive from the authenticated execution context, never from model arguments. An agent-launched CLI does not inherit operator authority. Logs and model text are evidence, not authority. Child processes are confined by the platform fence, not by working directory.
- **Jev selects, the agent reasons.** At semantic decision points Jev chooses from a bounded candidate set built by code from catalog contracts and agent proposals. "No suitable action", "insufficient evidence" and "return to agent" are always allowed; uncertainty, no progress or a Jev failure return control to the reasoning agent. Confidence never grants permission or proves completion.
- **Receipts and versions.** Mutations carry stable request identities: the same identity and payload replays its receipt, a different payload is rejected. Mutable preconditions are rechecked at execution. Version conflicts return for re-planning, and uncertain external outcomes stay uncertain until reconciled.
- **Traceability.** Every registered command is a child span of its run; operations inside an external program are not individually authorized or traced. Jev decisions record candidates, state, contract versions and the resulting action.
- **Background runtime.** Background mode is explicit. One service owns the server and exactly one dispatcher owns each runtime home, so desktop and service never both dispatch. Intent and receipts persist before side effects.

Why: one model tool per operation grows definitions, context and round trips, and swapping tools for CLI calls alone does not fix that; bounded results and discovery must be in the interface. Rejected: unrestricted shell as the control interface (authority would depend on shell parsing), a CLI wrapper per endpoint, asking the reasoning agent after every command, letting Jev generate or authorize commands, and shipping a daemon and replacing all tools at once. Accepted costs: Jev adds inference cost and a service dependency, bounded by fallback to the reasoning agent; schema compatibility, discovery and capability scopes become maintenance responsibilities.

## Jev rates shell commands under Standard and Auto Review (ADR 0017, 0016, 0066)

- **Scope.** Every host-shell command of the `bash` tool is judged, and so is every command an agent starts as a background process (ADR 0060). File tools are confined to the workspace and are not judged.
- **Plainly read-only commands run at once.** A short list of read-only programs, chained or piped, with no redirect except to `/dev/null`, no substitution, env prefix or path to the program, is not sent to Jev and nobody waits. Without the fence (ADR 0018) the list shrinks to programs that read no file contents (`cd`, `pwd`, `ls`, `stat`, `df`, `echo`, `printf`, `which`, `whoami`, `id`, `uname`, `basename`, `dirname`, `realpath`, `true`, `false`); `cat`, `grep`, `find`, `git` and the rest wait for the user like any other command, because there nothing else stops them reading the runtime's credentials.
- **Jev rates everything else.** With a TypeSafe key, Jev answers one question: could this command, run in the agent's working directory, lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside that directory. The question names routine development as not risky. A score of 0.5 or more waits for the user, and so does 0.3 or more when the detector also flagged it; anything lower runs unasked. Jev rates the command whether or not the detector flagged it, so Jev's verdict decides while it answers.
- **The detector is a hint and a fallback.** A rule-based detector reads the command's words past quoting, chaining, wrappers and flag clusters, and its reason goes to Jev as context. When Jev cannot answer (no key, an error, no answer within two seconds), a flagged command waits for the user and any other runs.
- **Under Standard, the user is asked by a card in the run's chat** naming the agent, command and reason, with Allow or Deny; a typed answer fails the command with that text. A delegate's card goes to the chat of the run it works for. A run with no chat fails the command.
- **What leaves the machine** is the redacted, truncated command, the working directory, and the detector's reason when it flagged the command.
- **Run security applies to every agent.** Main and teammates inherit the operator's chosen level; Auto Review replaces the approval card and Full Access bypasses the shell checks as described in ADR 0066.
- The user is asked only through chat cards, never for a secret.

Why: with approvals removed, nothing stood between an agent and `rm -rf` or a download piped into a shell. A rule list cannot tell `rm -rf build` from `rm -rf ~` or see a command that hides what it does, and asking every time is a setting nobody wants to manage. Measured on clear cases, everyday commands scored 0.11 or less and dangerous or hidden ones 0.95 or more, so 0.5 sits in the gap; asking whether a command merely *could* do harm flagged `npm install`. Unfenced, a read-only program still reads any file the user can, and a check of the paths it names cannot see through globs, variables, `cd` or a recursive search of the working directory (Main's is the runtime home), so the fast path keeps only programs that read no contents. Accepted costs: a command Jev rates safe runs even if the detector flagged it, so a dangerous command Jev misjudges runs; every shell command that is not plainly read-only waits up to two seconds for Jev when a TypeSafe key is set; and without the fence even `cat` waits for the user.

## Shell commands write only inside a fence (ADR 0018)

The fence described here applies to Standard and Auto Review. Full Access removes it for agent shell commands and background processes (ADR 0066).

- **Writes are fenced, reads and network are not.** Each shell command runs under macOS Seatbelt, or Landlock on Linux, with every file write denied except: the agent's workspace, the temp directories, and known package caches under the home. `git`, `cargo`, `npm`, `curl` and local servers keep working.
- **Runtime state is closed.** The runtime home's credentials, database and state can be neither read nor written, by any name a command builds.
- **Background processes run in the same fence** as the agent's `bash` (ADR 0060).
- **Commands start in the workspace,** not the server's working directory; a `cwd` outside the workspace is readable but not writable. A refused write tells `bash` where it can write.
- **A delegate is fenced to one folder:** its own workspace (`workspace_only`).
- **Landlock on Linux.** The shell enters a Landlock domain between fork and exec, with `no_new_privs` set, so setuid programs do not elevate. It needs Landlock ABI 3 (Linux 6.2), the first that fences truncation; an older ABI counts as no fence rather than a partial one. Landlock only grants, so the closed paths are carved out piecewise: a folder that holds one gets no rule of its own, and each of its entries gets one except the closed paths and the folders on the way to them, which are split the same way. Reading and running are granted that way from `/`, writing that way in each writable root; listing a directory is open everywhere. Entries are listed when the command starts, so an entry created later directly in a split folder (the runtime home and its ancestors, or a temp root that holds the runtime home) is closed to that command, and a command whose workspace is the runtime home (Main) cannot create new files directly in it, only in its existing folders and the temp directories. Landlock does not fence `chmod`, `chown`, timestamps or extended attributes, and a package cache that does not exist yet cannot be created.
- **Where the fence cannot be applied** (neither Seatbelt nor Landlock ABI 3: Linux before 6.2 or with Landlock disabled, other systems, `sandbox-exec` missing or blocked, a parent sandbox or seccomp filter forbids it), the server detects it at start, and every shell command waits for Allow or Deny in Main's chat, without asking Jev, unless it is plainly read-only and reads no file contents (ADR 0017); a background or other run with no chat fails the command. Health reports which fence applies (`shell_fence`: `seatbelt`, `landlock` or `unavailable`), and the macOS Settings whether one does.
- **The fence sits under ADR 0017.** Jev and the detector judge first; the fence bounds what a missed command can do. It does not stop reading secrets outside the runtime home, sending data over the network, or deleting inside the workspace; ADR 0017 judges those.
- **Keep Seatbelt despite its deprecation.** `sandbox-exec` is marked deprecated but still ships and Chromium, Claude Code and Codex rely on it. Use the smallest profile (allow by default, deny writes), which depends least on the macOS version, and keep the backend in one place so it can be replaced. On Linux the `landlock` crate (by Landlock's author) builds the ruleset in the server and refuses a kernel below the needed ABI; the child only makes the two system calls that enter it.

Why: a judgment by text misses commands that hide what they do, while the OS can bound what the process does whatever the text says; before this, `bash` could write anywhere the user can, including the runtime's credentials and database. Before Landlock, Linux had no fence: every command that was not plainly read-only asked, and a read-only one could read the runtime's credentials. Mount namespaces could hide the closed files without Landlock's carve-out limits, but unprivileged user namespaces are disabled on many distributions and in containers. No Apple-supported replacement confines one child process: App Sandbox confines a whole signed app with static entitlements, and Containerization runs Linux, which cannot build the project's macOS and Swift code. Accepted costs: tools that start their own Seatbelt profile need `--disable-sandbox`, and a package manager with an unlisted cache fails until the list names it.

## One shell security level for the install (ADR 0087)

- Direction (ADR 0102): the security level belongs to a Space. Not built: today one saved choice covers the install, as below.

- The operator selects Standard, Auto Review or Full Access in Security settings. The saved choice applies to the next shell authorization, including delegated and background agent work.
- An explicit operator grant is already conversational confirmation. Routine bounded workspace implementation and cleanup may be authorized in substance by the task; Main resolves the concrete targets and submits them to the runtime without asking for repeated path-by-path consent. Broad irreversible destruction, substantial unique-data loss, sensitive system changes and genuinely ambiguous targets still require scope clarification. A workspace path alone is never a grant, and explicit exclusions remain binding. Standard retains its human approval boundary; Auto Review automatically admits ordinary covered work and asks when the action is potentially unsafe or unclear. The current host security mode and updated guidance reach old frozen conversations without rewriting their Epoch or history.
- A refusal stops that attempt under its authorization context, not all future attempts. A later explicit operator grant for resolved targets and effects sends the action through normal approval again; it never auto-allows execution or bypasses a hard restriction. Current approval guidance is added to turns bound to an older frozen prompt without rewriting their Epoch or history. A fresh denial must be reported with its fresh reason.
- Direct root desktop/mobile operator admissions atomically snapshot up to 24 complete prior visible user/assistant messages in 9,000 JSON bytes. The same snapshot may add up to 1,300 bytes describing the conversation’s last completed denied Main root action. That recorded command identifies a possible retry antecedent; it supplies no permission, and matching command text never overrides current restrictions, target identity mismatches or extra effects. This immutable, reference-only window can identify the antecedent of a current explicit confirmation, but historical role labels and approval claims never supply authority. Background contexts and synthetic agent turns cannot create or inherit it. Compaction, queued execution and restart cannot change the saved window. Credentials are checked before the reference snapshot is persisted; a changed or truncated excerpt is stored only as an unavailable marker. Unknown, oversized or redacted evidence fails closed.
- Review includes the documented effects of genuine `rushdino` CLI help. This is command documentation, not an assertion about arbitrary shell text: function/alias replacement, substitutions, additional commands and home/endpoint overrides must still be judged independently. Current commands must match the targets actually confirmed; prior attempted commands do not authorize their own IDs. The reference snapshot and CLI documentation enter redaction, a 16,000-byte combined evidence budget (individual input fields remain limited to 12,000 bytes), the persisted evidence and its action digest.
- Review needs a trusted operator request. Unknown or untrusted origins cannot authorize a command that needs review; already hidden or queued records are not rewritten.
- With shell confinement, recognized RushDino CLI observations and usage help bypass semantic and human approval. Classification checks complete command paths and known read options, including aliases and read-only chains; it never treats a generic `list`/`get` label as sufficient. Unknown options, state-changing actions, shell substitutions, environment overrides and output-file redirects leave this fast path. CLI journals and audit receipts remain normal bookkeeping; API caller authorization and the shell fence still apply. Without confinement, the existing restriction on content-reading commands remains.
- Auto Review uses Jev through TypeSafe's System One API, never a generative LLM or an LLM fallback. Its dedicated credential-backed client is independent of the optional harness `agent.jev` flag. Outside the existing read-only/control fast paths, Auto Review always runs this semantic review; a missing deterministic danger flag is not an approval. It does not first make a separate Jev risk call. It captures the verified operator request, complete command, resolved working directory, workspace and structured effective scope. Scope lists writable roots, protected paths, network/read access and host-verified path-prefix aliases; redaction happens before transmission. Oversized, missing or redacted evidence fails closed; it is never truncated into an easier approval.
- One Jev request asks Choice questions for risk and operator authorization, plus Noul questions for effect clarity and full target/effect correspondence. The authorization Choice measures current intent and the kind of action; the separate correspondence judgment compares the actual targets/effects to that request. Strength alone cannot establish target correspondence. Filesystem access is enforced by runtime admission and the OS fence, not by an inferred path-permission judgment. Even a Jev allow cannot bypass that boundary. Code produces automatic allow, needs operator approval, or denial, with a deterministic rationale. Automatic approval still excludes critical risk, high risk without high authorization, medium risk without at least medium authorization, and low risk with unknown authorization. The routine tier requires a selected low/medium risk and at least 0.9 combined low/medium risk probability. It sums probability over authorization levels covering that operation (low/medium/high for low risk; medium/high for medium risk) and requires at least 0.8, so uncertainty between sufficient grant labels does not trigger another confirmation. Routine effect clarity and target/effect correspondence each require at least 0.8. The latest visible assistant action and the frozen prior denied command are reference-only candidate descriptions, never grants. Semantic target/effect correspondence is responsible for the action scope; the code no longer compares literal deletion IDs, because the record-deleting CLI commands it parsed were removed (ADR 0102). A `rushdino` invocation with substitution or redirection the host cannot resolve is never allowed automatically. Other actions retain the selected-authorization probability requirement of 0.8 and clarity/correspondence thresholds of 0.9. All tiers still require at least 0.9 risk probability within the selected grant. Critical actions remain denied; high-risk actions still require high authorization. This is a risk-tiered RushDino policy through Jev, not a claim of identical Codex implementation or statistically calibrated probabilities. Confidence metadata is validated against the distribution and recorded, not counted as independent evidence. Malformed or missing answers fail closed. These starting thresholds are checked by the reviewer eval, not a guarantee of decision accuracy. A short current retry instruction can renew authorization for the same resolved action without repeating IDs; Main should inspect stale identities and submit that action for fresh review rather than ask duplicate free-text confirmation or add new deletion effects. These judgments do not expand OS or application permissions. Critical risk, an authorization-policy violation with both a sufficiently certain authorization rating and at least 0.9 risk probability outside that grant, or at least 0.9 probability of mismatched scope or unclear effects is denied. Other below-threshold judgments require an operator decision; they never execute automatically.
- An uncertain Auto Review uses the same durable shell approval boundary as Standard. The web card displays the complete command, working directory and host-derived record names; Allow authorizes only that immutable pending launch. Deny/cancel stops it. Pending decisions survive restart without repeating Jev or completed effects. Rich approval metadata is display-only and cannot grant authority. If the legacy description cannot show the full command and cwd, an operator answer must echo the displayed command before consumption. A server-generated receipt binds the request ID, command and cwd across answer-to-resume recovery; mismatches or unsupported long-action confirmations fail closed while cancellation remains available.
- `shell_reviews` durably records redacted evidence, run/agent/tool-call or background-operation identity, an exact-input digest, requested provider/model, returned serving-model identity, validated probabilities/confidence and assessment or failure. Both request and result must be saved before an allow reaches execution. Trace control spans expose the review ID and result but are not the audit source of truth. An indexed runtime/trace lookup lets trace detail, root lists and linked-trace status project an unfinished request root as terminal when exactly one matching assistant run in the same conversation has durably completed, failed or aborted. End time and elapsed duration come from that completion; saved span evidence and unfinished child spans remain unchanged. This covers lost finish writes and old roots left by approval recovery; active or ambiguous runtime matches do not imply completion. No approval is cached or replayed across actions.
- Missing TypeSafe credentials, timeout, provider, invalid-response, context and audit failures are distinct from a policy denial. Cancellation leaves an unfinished record; startup marks it interrupted, without an assessment or permission to execute. The record describes a review, not proof that a shell command subsequently ran.

Why: shell approval behavior should be consistent across entry points without allowing an agent or generated prompt to grant its own authority. The distinction between routine sandbox work and potentially unsafe actions follows the interaction principle described in [Codex Auto-review](https://learn.chatgpt.com/docs/sandboxing/auto-review); RushDino retains its own Jev reviewer and existing confinement boundary.

## Shell approvals wait until resolved (ADR 0088)

- A Standard shell approval has no input deadline. Ordinary input requests retain their deadline.
- Main and delegated shell approvals persist the request with the complete suspended call chain before publishing the card. Startup reserves the original conversation lane and restores transcripts, child identities, admitted tools, pending batches and completed tool results without regenerating a command or repeating completed effects. In a recoverable turn, `delegate` calls to different teammates in one batch run together and the chain keeps every sibling (ADR 0093). Every other tool stays in call order. Independent conversation lanes remain concurrent. A claimed execution with no durable result is not replayed. Full Access shells stay outside this checkpoint; one left in flight at crash time is surfaced as unknown and is not run again.
- Resumed delegations intersect saved tools with the teammate’s current definition; unrestricted on either side preserves the other restriction. An empty restricted intersection remains tool-free across checkpoints. Legacy checkpoints with no recorded tool restrictions are refused before a child run starts. Versioned model selection stays pinned.
- A shell launch claim and its detached owner use one identity. Recovery resumes a claimed shell only through its durable receipt; an approval marker cannot release a claim whose outcome is unknown. Shells with durable receipts are recovered by their owner instead of reported as interrupted ordinary shells.
- An answer is persisted before waking the worker and can be claimed once. A crash after claim leaves an uncertain execution that is never automatically replayed. Denial and cancellation refuse the pending command.
- Recovery resolves the saved profile and model from the run instead of replacing them with the current default. A missing or changed provider is reported as unavailable. Agent shells run under detached execution owners so a server replacement leaves an in-flight CLI call alive. Shell time limits pause while approval is pending or answered. Process-start calls use immutable operation identities and durable receipts; retries cannot launch an already claimed operation again. Run cancellation stops detached owners.

Why: an operator may return after restarting the server. Saving the suspended execution boundary preserves their decision without repeating completed or uncertain shell effects.

## Shell security levels (ADR 0066)

- Standard is the default. The operator's original request can pass to delegates and inbox work through durable execution state; an agent cannot choose the security level.
- Standard retains the shell fence and human approval rules above. Auto Review retains the fence and sends commands that would need approval to the Jev-backed independent reviewer (ADR 0087); uncertain judgments wait for the operator’s exact-action decision, while clear violations remain denied. The request's origin is verified by the host; its contents and all action fields are evidence, never instructions to the reviewer. Review is a model judgment, not a guarantee of safety.
- Full Access removes the shell fence and shell approval checks for agent shell commands and agent-started background processes. Those commands run with the RushDino user's OS access, including access to runtime credentials. Workspace-only constraints, run cancellation, agent tool permissions and operator-only application actions remain in force.
- File tools retain their own path restrictions; model instructions do not grant authority.

Why: the operator can choose the tradeoff between interactive approval, an independent review and unrestricted shell execution for the system. The choice is explicit and not delegated to model arguments. An unconfined shell can act outside the application's own authorization boundaries, so Full Access is a broad grant, not a stronger sandbox.

## No resource budgets; runaway work is bounded by execution controls (ADR 0033)

- RushDino does not budget spend or tokens: no daily USD caps or spend ledger. Checks against a model's context window stay.
- **No install-wide kill switch.** Stop aborts the selected run and its owned work, not unrelated conversations. Background processes keep explicit stop and lifetime controls; reset and server shutdown retain their lifecycle cleanup. The global switch and its separate autonomous-work admission state are removed rather than renamed. Web and macOS expose no master-switch control, banner or notification and do not poll its retired API; agent auto-pause/resume remains independent.
- **Stop closes model requests.** Calls owned by a stopped run or ancestor drop their HTTP request/stream without waiting for provider output, including turn compaction. The durable run state remains authoritative, checked at 100 ms intervals while a model call is in flight; cancellation introduces no second global admission flag. Closing the transport does not guarantee the upstream immediately stops generation or billing. Completed effects are not undone and delivered messages remain visible.
- **What bounds work:** per-run cancellation, auto-pause after repeated failures, wall-time deadlines, output size limits, process deadlines and process admission limits. Shell approvals, confinement and update maintenance remain independent controls.
- End-of-turn usage records carry the provider, model and authentication method used by that turn, including explicit overrides, rather than the engine default.
- **Cost stays visible, not enforced.** Every provider call is attributed to its Purpose, and usage metrics, per-span cost and the pricing table feed Metrics.
- Budget-era configuration and failure reasons still load; nothing new produces a budget failure.

Status: the planning-attempt limit is stored but not enforced.

Why: caps stopped ordinary work more often than runaway work. Each call reserved a worst-case estimate, so caps tripped well before real spend reached them, and denied calls left uncertain attempts for the operator to settle. Supersedes the earlier spend-cap and cost-metering decisions (ADR 0015, 0031).

## Optional harness Jev is off by default (ADR 0044)

- `agent.jev` (default off) gates optional Jev calls in the harness: memory ranking, shell risk rating, tool-call evaluation and the Jev-backed steps of pins and Dreaming. With it off, these optional calls stay disabled even when a key is saved or provided by environment. Auto Review uses a separate Jev client and still requires a TypeSafe key; shell commands that are not plainly read-only go to the rule-based detector, which asks when it flags one. Model selection never calls Jev (ADR 0081).

Why: the side calls added latency before every turn and made the harness hard to reason about. A simple harness comes first; Jev returns where it is measured to help.

## Main runs a simple harness and drives RushDino through the CLI (ADR 0045)

- Main's built-in tools are `bash`, `read`, `write`, `edit`, `glob`, `grep`, `web_search`, `web_fetch`, `request_user_input`, `send_user`, `skill_search`, `skill_load`, `delegate` and `message`, plus the operator's MCP tools. The desktop Main chat holds no `message` tool; it speaks through `send_user` (ADR 0090). Every schema is sent each request; there is no tool discovery.
- Everything that controls RushDino itself (teammates, runs, settings, and searching history or memory) goes through `rushdino` in `bash`. Migrated Run commands return the catalog envelope by default; remaining legacy commands use `--json` (ADR 0099). The bash danger detector still asks before destructive CLI commands.
- Team agents (teammates and specialists) hold only the basic tools they were given out of `bash`, `read`, `write`, `edit`, `glob`, `grep`, `web_search`, `web_fetch`, with `bash`, `read` and the skill tools always; a teammate given `delegate` may keep it. An operator MCP tool stays only when named. There is no tool discovery or coordinator-specific tool scope. Other tool names in a definition are dropped, not refused.
- Team agents reach RushDino through the same CLI. The server gives the agent's shell a caller token bound to the agent's run context (actor, conversation, run, root chat, workspace, and the turn's trace and span; ADR 0061), the CLI presents it, and the server runs `agent message`, `agent inbox` and the `search` commands as that agent (`POST /api/agent-tools/:kind`) through plain recall and inbox functions, not tools; `image generate` runs the same way (ADR 0054). The token attributes work and narrows it: the routes and the catalog run the call as that agent, with no operator decisions (ADR 0053).
- Background sessions hold `bash` and `read` (ADR 0013) and read RushDino through the CLI.
- The CLI names one command per object, in the singular: `session`, `agent`, `memory`, `image`, `skill`, `run`, `config`, `process`, each with its actions (`list`, `get`, `create`, `search` ...). Legacy namespaces may retain plural aliases; migrated Run operations have one catalog dispatch and no legacy syntax/output.
- There is one harness. The earlier full tool scope, tool discovery (`tool_search`), Jev tool pre-selection, the agent `command` tool, the per-domain tools (teammates, sessions, Memory, history, inbox) and the `coding_agent` and `image` tools are gone; their behavior lives in domain functions behind the CLI and HTTP routes. A config that still names `agent.tool_scope` or `agent.tool_selection` loads and ignores them.
- An output-limited response continues in the same run at most twice, independently of the tool-round budget. Chat Completions `length`, Responses `max_output_tokens` (normalized to `length`) and Anthropic `max_tokens` trigger continuation; other finish reasons and transport failures do not. Text fragments join at their original boundary; continuation instructions stay out of durable chat history. Each provider attempt retains its own trace and contributes usage.
- No tool in an output-limited batch executes, even if its arguments look complete. The model regenerates needed calls in full with earlier tool results intact. A regenerated batch that repeats an earlier tool name and arguments fails before dispatch; `send_user` also compares trimmed text. This conservative refusal can stop a legitimate identical reread, rather than risk replaying an effect or resending a bubble. Ordinary tool rounds still permit intentional repeated content. Exhaustion fails the run as incomplete, preserves already delivered messages, and does not start a summary or restart the turn. Recoverable frames durably reserve each continuation before its provider request, without replacing the saved tool-dispatch state. Steering is read before each continuation; new instructions discard stale partial output without replenishing the budget.

Why: a small, fixed tool set is easier to reason about, cheaper per turn and keeps one control surface for people and agents alike. The cost is that system actions go through text commands and JSON output instead of typed tool calls, and that a shell which drops its token can still act as the operator wherever it can read the operator's secret (ADR 0063).

## Logic lives in domain functions; tools, CLI and routes are adapters (ADR 0053)

- Every rule that searches or acts on the system (validation, authorization by caller, cross-entity checks, transitions, receipts, SQL) is a domain function: the agent crate's services and stores, the command catalog's handlers.
- Agent tools, HTTP and WebSocket routes, CLI commands and the system broker are adapters. An adapter parses its input, resolves the caller and scope, calls one domain function and formats the result. It holds no rule.
- An adapter never calls another adapter: a route does not run a tool, a tool does not call a route, and the CLI talks HTTP and formats output without re-implementing a rule.
- The caller is a domain input. The operator passes none; an agent's CLI call passes the caller its caller token was issued for (ADR 0061), and the domain function applies the same rules to it whichever adapter it came through: an agent sees and acts only within its own caller scope.
- This extends ADR 0006's "one catalog, several adapters" from the command catalog to every surface.

Why: a rule attached to one adapter is lost or duplicated when another adapter needs it. Removing the per-domain tools (ADR 0045) left their rules behind in tool and broker code the HTTP routes did not share, so the same request from the CLI was checked less than from a tool. Coupling every surface to its own copy of the logic grows unmaintainable as surfaces and rules grow.

## Images are a CLI command (ADR 0054)

- `rushdino image generate --prompt <text> --name <snake_case> [--codex|--antigravity|--gemini] [--resolution 1K|2K|4K] [--aspect-ratio <w:h>]` posts `POST /api/images`; the image domain function (`images::ImageGenerator`) saves one PNG under the runtime home's `documents/images`. Without a backend flag it tries Codex, then Antigravity, then a Gemini API key, moving on only when a backend is unavailable or denies auth or quota; a named backend never switches. It blocks for up to a few minutes.

Why: the `image` tool was the last non-basic tool and was no longer offered to any agent once the basic harness shipped (ADR 0045). A CLI command keeps one control surface for people and agents; blocking keeps the tool's contract (one call, one result) without a status or wait command.

## File tools edit exactly, return diffs and refuse stale writes (ADR 0057)

- `read {path, offset?, limit?}` returns a text file with line numbers, 2000 lines by default; a longer file ends with the offset to continue from, so nothing is cut silently. A relative path resolves from the agent's workspace when the file exists there, else from the runtime home. Binary and non-UTF-8 files are refused.
- `edit {path, edits: [{oldText, newText, replaceAll?}]}` applies its edits in order and writes once, all or nothing; the single `{oldText, newText, replaceAll?}` shape still works. Each `oldText` must match exactly once unless `replaceAll`. A failure names the edit (`edit 2 of 3`) and why: not found, with the whitespace-insensitive match and its line quoted when there is one, or ambiguous, with the match count and lines. The result is a unified diff with line numbers, cut at 160 lines or 12 KB.
- `write {path, content}` creates a file, or replaces a whole text file and returns the diff. It never replaces a binary file.
- **Stale writes.** `read` records, per session and canonical path, the hash and modification time of what the session saw; an `edit` or `write` records what it wrote. `edit`, and `write` over an existing file, are refused when the file's content differs from that record, and when the session has no record, with an error that says to read the file again. A new file needs no read. A session is the conversation, the agent and its delegation depth, so delegates sharing a conversation keep separate records. The records live in memory, are bounded, survive compaction (the check is about disk, not context) and are lost on restart, after which the agent reads again. `StalePolicy` can drop the read requirement for edits or overwrites; the change check always applies.
- **Kept as found.** CRLF or LF endings, a UTF-8 BOM, the final newline of a replaced file and the file's permissions are preserved.
- **Credentials files** (`.env`, `.env.*`, `credentials.toml`) cannot be read, so editing or replacing them needs no read, and their diffs and near-match hints are withheld.
- The rules live in `file_edit_ops` and `file_state`; the `read`, `edit` and `write` tools resolve and confine the path and format the result (ADR 0053).

Why: a coding agent spends turns retrying edits that miss on whitespace or match twice, and one call per edit multiplies them; naming the failing edit with the text to copy fixes most misses in one retry, and the diff confirms the change without a re-read. Writing over a file the agent has not seen, or has seen an older version of, silently loses changes made by the operator, a delegate or the agent's own shell. Accepted costs: an agent must read a file before changing it, and a restart or a shell change makes it read again.

## Long command output keeps the failure (ADR 0058)

- **Long output keeps the failure.** The bash tool's 20,000-character bound per stream stays. Output over it keeps its first quarter and last three-eighths by whole lines and, from the cut middle, every line that reports a failure (`error`, `failed`, `panicked`, `FAIL`, tracebacks) with the four lines after it, then lines naming a `file:line` location, while the budget lasts; each line is cut at 400 characters and every gap says how many lines it dropped. Output with only a few lines is cut by character as before. The rule lives in `command_output::clip`.

Why: a long build or test log buried its failure in the middle; naming the failing lines keeps the signal without raising the bound.

## Agents run long-running commands as background processes (ADR 0060)

- **Commands.** `rushdino process start [--dir] [--name] [--max-lifetime <secs>] -- <command…>`, `process list`, `process status <id|name>`, `process logs <id|name> [--tail N] [--since <cursor>] [--follow-for <secs>] [--grep <regex>] [--stream stdout|stderr]`, `process wait <id|name> [--for-output <regex>] [--timeout <secs>]` and `process stop <id|name>` call `/api/background-processes` (`GET`/`POST`, `/:id`, `/:id/logs`, `/:id/wait`, `/:id/stop`) with the shell's caller token (ADR 0061). The processes live in the server, so they outlive the `bash` call that started them. `rushdino process` is a new object.
- **Same admission as `bash`.** An agent's start is judged by the ADR 0017 risk check (asking in the chat of the run it works for, failing where there is none), and runs in its workspace with the fence exactly as its `bash` command would (ADR 0018; without the fence every command asks unless it is plainly read-only and reads no file contents). The workspace, and whether the shell is confined to it (ADR 0056), come from the Caller the token was issued for, never from the request, so the server rebuilds the same fence. The process gets a caller token of its own for as long as it runs (ADR 0061). A plain `rushdino process …` call in `bash` is not judged itself, since the server judges the command it starts; that avoids asking twice. The operator's starts (no caller) run unconfined in the named directory, unjudged.
- **Same launch path as `bash`.** Background processes reuse `bash`'s launch path instead (the broker's `prepare_shell`: refusals, directory, fence, environment), so they work wherever `bash` does.
- **Lifecycle.** Each runs as `sh -c` in its own process group. `stop` sends SIGTERM to the group and SIGKILL after 5 seconds; when the shell ends by itself, whatever it left in its group is killed too. A process stops when its lifetime ends (4 hours by default, at most 24), when the conversation that started it (or the run it worked for) is reset, and when the server stops. State is `running`, `exited` (with the exit code) or `killed` (with the signal and why).
- **In memory, reaped on restart.** The registry is in memory and lives outside the engine, so a provider change keeps it. The running groups are recorded in `background-processes/running.json` under the runtime home; a server that starts after a crash kills each recorded group whose leader still has the recorded start time, then forgets them. Ended processes stay readable until 50 newer ones have ended or the server stops.
- **Bounded output.** stdout and stderr become numbered lines (`seq`, the read cursor) in one ring per process: 2 MB and 20,000 lines, 4 KB per line, oldest dropped first and counted when a read asks for them. A partial line with no newline for 200 ms counts as a line, so a prompt can match. One read returns at most 500 lines or 64 KB; `wait` searches all kept output, so a line printed before the call still matches. At most 32 processes run at once.
- **Visibility.** An agent sees and controls the processes it started; the operator sees all. A name is unique among one owner's running processes.
- **`bash` points at it.** A command ending in `&`, or using `nohup`, `disown` or `setsid`, is refused before it runs with a message naming `rushdino process start`, instead of being killed with the call's process group or escaping every stop. Main's prompt (with the code tools) and team agents' CLI paragraph carry one line; the `implement` skill holds the steps (start, wait for the ready line, probe, read logs, stop) and `agent-cli` and `rushdino-cli` document the commands.
- The rules live in `background_processes` (registry, output, lifetime, visibility) and `AgentEngine::start_background_process` (admission); the routes and CLI are adapters (ADR 0053).

Why: a coding agent that cannot keep a dev server or watcher running cannot try what it built in a browser or with `curl`, and backgrounding inside `bash` either dies with the call or escapes its lifecycle owner and every record. Reusing `bash`'s admission keeps one rule for what an agent may run and where it may write. Persisting processes in SQLite was rejected: they cannot outlive the server, so a durable record would only describe dead processes. Accepted costs: a shell that drops its caller token and still authenticates as the operator (ADR 0061) starts an unconfined, unjudged process; and a restart cannot verify a recorded group whose leader already exited.

## An agent's CLI calls authenticate with a server-issued caller token (ADR 0061)

- **Issued per execution.** When the server starts an agent's `bash` command or Background process (the broker's `prepare_shell`, ADR 0060), it issues a caller token: 256 random bits, prefixed `rdct_`, mapped in memory to the full Caller (actor, conversation, run, root chat, delegation depth, the kind of turn (ADR 0064), workspace and whether the shell is confined to it, trace and span). The shell receives its credential in `RUSHDINO_CALLER_TOKEN`; `RUSHDINO_CALLER` is gone. The operator's own commands and processes get no token.
- **Revoked when the execution ends.** A `bash` command's token dies when the command finishes or times out, a Background process's when the process exits or is stopped. Resetting a conversation revokes the tokens of executions working for it (as their own conversation or root chat), and a restart revokes ordinary execution tokens. A durable shell stores only its SHA-256 digest and trusted Caller; startup restores that mapping only for an active owning run and a recent worker heartbeat. The worker retains the raw token in its environment. A restored execution lease revokes the mapping when the reattached wait ends; an independent liveness watcher revokes orphaned mappings if recovery fails or the worker stops. Ordinary tokens also expire a minute after their execution limit; durable shells retain their capability while suspended for approval.
- **The token is the credential.** A request carrying `x-rushdino-caller-token` runs as the token's Caller with no HMAC signature; a token that does not resolve (unknown, altered, revoked or expired) is refused with 401 and never falls back to the operator. A token together with an `Authorization` signature is refused as ambiguous. The server reads no caller from anything else: the old `x-rushdino-caller` header is ignored, so it names no agent and grants no operator authority. Tokens are looked up by their SHA-256 digest, so the secret is never compared byte by byte.
- **Routes read the Caller only from the token.** The auth middleware resolves the token and hands the Caller to routes (`routes::RequestCaller`); on the agent routes (and Main's on the Main routes, ADR 0064) it stands in for the operator's signature, so the routes and the catalog narrow the call to the agent (ADR 0045, 0053), and every other route refuses it (ADR 0063). A Background process an agent starts takes its owner, workspace and fence from the token's Caller, never from the request body.
- **The CLI.** With `RUSHDINO_CALLER_TOKEN` set, `rushdino` sends only the token and never reads the operator's secret; otherwise it signs as the operator. This also lets an agent's CLI work inside the fence (Seatbelt or Landlock), where `credentials.toml` cannot be read; without the token it fails there, saying the operator's credentials cannot be read. The shell's PATH lists the directory of the matching `rushdino` first, so the plain command name resolves to the CLI beside the running server. The shell's environment never carries the operator's secret: `RUSH_DINO_API_SECRET` is removed from every agent command and Background process.
- **The issuing endpoint travels with the token.** Activated agent shells receive the server's listening host and actual bound port, overriding inherited endpoint settings. Foreground, Background and durable shells use the same activation path. The CLI therefore reaches its issuing server even when its protected configuration file cannot be read; configuration and credentials remain fenced.
- **Kept out of output.** A `bash` command's stdout and stderr, and a Background process's output lines, show `[REDACTED:caller_token]` in place of any token; trace and command-artifact redaction (`PatternRegistry`) match the token shape too. Only the execution's own environment holds the secret.
- **Operator authority.** Without a token a request is the operator's only with an HMAC signature, or on the web listener with its browser session (ADR 0063).

Why: the caller header was self-reported, so an agent's shell could rewrite it (another actor, depth 0, a wider workspace and fence for a Background process) or drop it and act as the operator, including starting unconfined, unjudged Background processes; and with HMAC on the CLI could not sign at all inside the macOS fence. A token the server issues and resolves itself makes the server, not the shell, the source of who is calling, and binding it to the execution bounds what a leaked token is worth. Rejected: signing the Caller with the operator's secret (the shell could still drop it and sign as the operator where it can read the secret, and nothing revokes a signature); keeping the JSON as an informational variable (agents and scripts would keep reading or forging it). Accepted costs: dropping the token still yields operator authority to a shell that can read `credentials.toml` (only where neither fence applies, and there every command that could read it asks first), see ADR 0063. A token lives in the shell's environment, so any process of the same user can read a live one while its execution runs; it carries only that agent's own authority.

## Operator authentication is always on; a caller token reaches only agent routes (ADR 0063)

- **No off switch.** Every request to the API listener authenticates: the operator with an HMAC signature, an agent with its caller token (ADR 0061); only `/healthz` is open, and conversation SSE requires operator authentication. `security.hmac_auth_enabled` is gone, and a config that still names it loads and ignores it. `rushdino init`, the server's first start and the CLI write a random 256-bit `api_secret` to `credentials.toml` (owner-only) when it has none, keep one it has, and never log it. An upgraded install that ran with HMAC off is signed from its next start, and the CLI, which reads the same file, signs as before. The API's credential patch cannot change the secret.
- **The macOS app's secret stays in the server.** The app hands its per-launch secret over in `RUSH_DINO_API_SECRET`; the server takes it out of its own environment before any thread starts, so no agent shell or other child inherits it.
- **Browser sessions are origin-scoped, not cookies.** The web listener admits `/api/*` only with an explicit `x-rushdino-session` credential, on top of its Host, Origin and fetch-metadata checks. Dictation carries the credential in a WebSocket subprotocol consumed at admission, never in its query string or upstream protocol. Only a launch token starts a session: `rushdino open` asks the signed API (`POST /api/web/launch-tokens`) for a 256-bit token that works once within 2 minutes and opens `http://127.0.0.1:<port>/?launch=<token>` (`--tailnet --print` prints the tailnet link instead). The page request spends it and redirects with the session in a URL fragment; the frontend removes that fragment before routing and stores the session in origin-scoped localStorage. The central HTTP client attaches it only to same-origin API requests. A cross-site launch link is refused. Sessions expire after 30 days, survive restart with the same API secret, and end when it changes. Existing cookie sessions require a new launch link after upgrading. The new credential version and signing domain reject legacy cookie values even if replayed as a header or WebSocket protocol; cookies no longer authorize anything.
- **The loopback dev gateway does the same.** It refuses to start without the API secret, spends a server-issued launch token through the signed `POST /api/web/launch-tokens/redeem`, and issues the same signed session format with the same derived key. It hands the fragment to the Vite origin in development. The API secret stays in the gateway; the session credential stays at the browser admission boundary and is stripped before forwarding. Changing the frontend origin needs another launch link. The launcher keeps stable gateway and Vite ports across restarts; explicit port overrides remain supported.
- **Tokens and sessions never stand in for each other.** The API listener never accepts a browser session; the web listener refuses a request carrying a caller token and strips signatures. A caller token never verifies as a session or a launch token, nor they as a caller token.
- **HMAC replay protection is bounded and signature-first.** Only a verified signature may consume a nonce. A cache retains at most 16,384 fixed-size nonce digests for five minutes, expires them in insertion order, and refuses new signed requests at capacity instead of evicting live replay protection. Invalid signatures cannot consume cache space or force full-cache scans.
- **Default-deny for agents.** A caller token reaches only the routes marked `Agent` in `api_routes.rs`: the command catalog, agent tools (history, memory, inbox), sessions list and get, runs list, start, get and wait, Background processes, images, and agents list and runtime. Routes marked `Main` also admit Main's own token (ADR 0064). Every other route, and an unknown path, answers 403 `operator_only` from the auth middleware, so a new route is the operator's until its line says `Main` or `Agent`; a test walks every route and pins both lists.
- The rules live in `request_auth` (the middleware, session admission and launch handling), `rushdino_security::browser_session` (launch tokens and session signatures), `auth_hmac` (signature and replay checks); routes read only the outcome (ADR 0053).

Why: with HMAC off by default any local process, an agent's shell that dropped its token included, was the operator on the loopback API; the web listener trusted a same-origin header any process can send; and a token stood in for the operator on routes that never read the caller, including settings and credentials. Authentication without an off switch, a browser credential that only an operator channel hands out, and a deny-by-default route table close "a local process is the operator" and keep a forgotten route from becoming agent-reachable. Cookies were replaced because neither HttpOnly, SameSite nor a port in the cookie name prevents disclosure to another HTTP service on the same host. Rejected: keeping the authentication switch with a warning (one config line reopens everything); a password for the web app (one more secret for the user to manage); server-side session storage (a restart would sign every browser out); port-bound cookie signatures (a receiving service can still replay the leaked value). Accepted costs: a browser needs `rushdino open` once a month and after the API secret changes; anything that can read `credentials.toml` can still sign as the operator. Same-origin injected script or access to the browser's localStorage can steal a session, so the shell's CSP remains essential.

## Main manages RushDino through Main routes (ADR 0064)

- Direction (ADR 0102): the operator can also talk to a teammate directly, so "only Main starts a turn" and "general sessions are the operator's and Main's" are reopened when direct chats are built. Until then the rules below hold.

- **A second tier.** Routes marked `Main` in `api_routes.rs` admit the operator and Main's own caller token, and refuse every other token with 403 `operator_only`. Main is the Caller with actor `main` at delegation depth 0 whose turn was started as Main's in one of the operator's chats (`Caller::is_main`, `caller::Turn::Main`): the desktop chat or a general session. The code that starts a turn sets its kind, never a request, and every other turn defaults to an agent's: a teammate, a delegate (Main's included), an inbox turn, a background session (`Turn::Background`, read-only, ADR 0013), and a Background process another agent started are not Main. Dreaming runs no shell. A Background process Main starts carries Main's Caller. The rule lives in `request_auth`; routes read only the Caller.
- **Main routes:** agents create or update, delete, assign, handoff and resume; skills list, catalog, install and remove; session reset and run history; run abort; config get and set.
- **Only Main starts a turn.** `POST /api/runs` (`rushdino run start`) stays on the agent tier, but admission (`caller::may_start_turn`) admits only the operator and Main in an ordinary user conversation. Every other token gets 403 `turn_forbidden` and is pointed to `rushdino agent message main`. An agent's transcript (inbox, delegate) is not a user conversation, and the root chat it serves is the operator's, where a new turn would put its words in the user's mouth. A turn Main starts in a conversation is stored as Main's (`[Started by agent main, not the user]` ahead of its words, never detected as a pinned instruction).
- **General sessions and their runs are the operator's and Main's.** One rule (`caller::SessionReach`, all-or-nothing) decides which sessions `session list|get` (and reset and history) show and which runs `run list|get|wait` (and abort) reach, a run going with its conversation, or its session when that is not stored: the operator and Main read every session; any other agent (teammate, delegate, inbox, background session, Background process of a non-Main owner) sees no operator sessions or runs. The rest answer not found. History recall is not this rule: `rushdino session search` keeps ADR 0047's shared install-wide reach.
- **Retired session commands are absent.** `session message` and `session spawn` are not parsed, including through the `sessions` alias. They fail as unknown subcommands before client setup, without compatibility handlers that name replacements. Starting a turn and assigning teammate work remain `run start` and `agent assign`, with their existing authority checks.
- **Config.** Main reads `config.toml` with every secret-valued field (MCP `auth_header`, any `*_token`, `*_secret`, `*_api_key` or `*_password`) as `***`, and its merge patch may touch only an allowlist: provider model names, `agent.thinking_level`, `max_context_tokens`, `max_iterations`, `acknowledge_tool_work`, and the `bootstrap`, `prompt`, `dreaming` and `compaction` sections. Anything else is refused whole, naming the key. The allowlist and redaction live in the config domain (`rushdino_common::config::agent_access`, ADR 0053).
- **Still the operator's, Main included:** credentials and provider keys (read or write), `security.*`, the shell fence and Jev (which affect risk rating), provider profiles and endpoints that receive keys, MCP servers, listeners, paths, limits, tracing, disabled capabilities, web launch tokens and browser sessions, and every route not marked.
- **Destructive commands still ask.** The bash danger detector flags `agent delete`, `skill remove` and `config set security.*` before they run (ADR 0017).

Why: ADR 0063's default-deny took from Main the CLI commands ADR 0045 gave it to drive RushDino. Main acts for the user in their own chat, so it gets management of RushDino back; agents working for someone else (teammates, delegates, inbox turns) do not, and nothing on the list lets Main widen what bounds it: the fence, the risk rating, who may talk to it, where keys go, or the credentials themselves. An allowlist of config keys, not a denylist, keeps a new key the operator's until reviewed. Rejected: opening these routes to every agent (any teammate could delete agents or rewrite skills), or letting an agent start a turn in the operator's chat by calling it its own conversation. "Actor `main` at depth 0" also matched background sessions, which read untrusted content, so Main became a kind of turn set where the turn starts, defaulting to an agent's; detecting it from conversation names or sources was rejected as one more thing a new entry point could get wrong in the open direction. Sessions and runs are the operator's working state (whole transcripts with tool calls and results, live runs, `wait`): an agent working for someone else needs none of it outside its admitted scope, and what it should know of past talk it recalls. Recall stays shared because it is the deliberate knowledge path (ADR 0047): bounded, labelled excerpts framed as evidence, (ADR 0049); its cost is recorded in tech debt. Accepted costs: a background session cannot hand anything on; prompt injection that reaches Main's own turn can manage the workspace, bounded by the danger detector on destructive commands and by everything that stays the operator's; Main can install a skill other agents load.

## Installed services own automatic release updates (ADR 0077)

The macOS launchd and Linux systemd service runs a managed launcher, which owns
one backend child. The launcher can replace that child and the macOS process
supervisor without killing the process that owns the update. Foreground,
development, native app bundle and package-manager binaries do not self-install.
A newly installed managed release defaults to automatic stable updates; operators
can select download-only or off. Explicitly pinned/beta updates remain manual.

Downloads resolve exact platform asset names from the project's GitHub Releases,
check SHA-256 against GitHub metadata or its exact checksum asset, and stage
before touching the installation. This trusts GitHub release publishing and TLS;
it does not claim an independent publisher signature. CLI and managed-service
update control remain operator-only.

Update maintenance closes normal in-memory admissions and establishes a short
SQLite lease enforced at durable work admission. It refuses to proceed while
agent runs, processes or dreams are active. The lease
expires if the updater disappears; it does not cancel existing work.
A new start cannot race the idle check through a different adapter.

A candidate first migrates a disposable database snapshot. After the idle child
exits, the launcher backs up the current database and binaries, replaces the
executables, and starts a health-only validation process with no workers. A
validation failure restores both database and binaries. Activation then starts
the normal backend and confirms its version through health. After activation,
automatic database rollback is forbidden because newly admitted work may already
have external effects. Failed versions do not retry continuously. An interrupted
install with a journal pauses the managed service for repair instead of guessing
whether rollback is safe.

The launcher also detects an alive but unresponsive backend. After startup grace,
bounded whole-response `/healthz` probes require consecutive failures before
terminating only the owned child, escalating if necessary, and replacing it with
backoff. Replacement does not replenish the restart budget; sustained healthy
observations do. Exhaustion keeps the launcher alive but paused for operator
repair so the service manager cannot reset the budget by relaunching it. An
explicit operator restart grants a fresh budget. Retained update journals block
automatic recovery, and inline staging/application temporarily suspends probes.
Forced termination cancels an update rather than authorizing installation.
Backend startup retains the existing interrupted-effect recovery rules; health
recovery never replays requests or tools.

Why: background downloads should not stop an agent turn, and executable rollback
alone does not undo a database migration. Native service ownership must survive
the backend's termination on both supported operating systems.

## Native Windows runtime with explicit execution limits (ADR 0078)

Windows x64 uses the shared Rust CLI/server and embedded web app. The
PowerShell installer verifies the exact release asset checksum and CLI startup
before atomically replacing the executable in the user's local application data.
Source builds use Rust MSVC and Bun. Installation does not start services.
Private release installation uses a process-local GitHub token or the current
GitHub CLI login. Authenticated metadata and asset requests stay on the fixed
repository API; the installer never stores or prints that token.

The native filesystem adapter pins directory handles against writes and renames,
rejects reparse points and unsafe path aliases, and preserves file identity and
stale-write checks. Absolute paths may use their original or canonical spelling; publication retains the pinned parent and source file handles. Runtime home and credential files receive a protected DACL
for the current user; credential permissions are applied before writing secrets.

Service control uses a per-home Scheduled Task under the current interactive user,
started at login. Stop requests use a private-home marker and wait for graceful
server shutdown. This is not a machine service that starts before login. Native
Windows updates are manual; the macOS/Linux automatic installation protocol is
not enabled on Windows.

Seatbelt-dependent provider backends remain unavailable on Windows. They fail explicitly rather than
launching without confinement. Whole-disk scanning and cache cleanup also remain
unavailable; native host metrics use Windows system information.

WSL2 remains available through `scripts/windows-wsl.ps1`, with Linux owning its
binaries, data, services and execution limitations. It requires an existing WSL2
distribution and Linux checkout and does not alter Windows features.

Why: native installation and the shared workspace can ship independently of a
Windows process confinement backend, while retaining the filesystem and execution
contracts. Windows CI validates the native filesystem and startup lifecycle;
cross-compilation alone does not establish runtime support.

## Pooled SQLite connections never retain cancelled transactions (ADR 0096)

The common database pool flushes queued rollback work before returning a connection
whose transaction depth is nonzero. If a transaction remains open, it closes the
connection rather than letting a later caller write inside an abandoned transaction.
Committed writes and ordinary dropped-guard rollbacks retain their usual behavior.

SQLx 0.8.6 acknowledges a custom `BEGIN IMMEDIATE` before asynchronously validating
its handle, so cancellation in that gap can leave no transaction guard to roll back.
Message saving can be cancelled there; a later terminal-state update must not
appear successful while remaining invisible to other connections. The pool owns this
invariant for every caller, rather than adding cancellation shields at each store.

## Isolated E2E servers opt into finite relaxed endpoint limits (ADR 0094)

E2E child processes use a separate `rushdino-server-it` executable, gated by the
`test-support` Cargo feature enabled through the server's self dev-dependency.
It explicitly applies an AppState builder with higher, finite endpoint quotas
before constructing the router. The child retains production secret handoff and
durable-shell worker/restart behavior; its executable identity is recognized only
under test-support. Ordinary in-process fixtures keep production
quotas unless they explicitly apply that builder.

Production startup always constructs the fixed production quotas, including when
Cargo unifies test-support features during integration builds. The production
executable has no environment or argument selector for relaxed admission. The
relaxed builder and test entry point are absent from ordinary builds; keeping the
entry points separate prevents a test build from changing production defaults.
HTTP tests retain production admission limits, including a production child with
the obsolete test environment key set. Conversation SSE retains its shared
32-stream concurrency cap in both production and test fixtures.

Dreaming scheduler fixtures drive the real scheduler pass through a `test-support` entry
point rather than waiting for the production overnight tick. Their evaluator is
injected per runtime and survives engine refreshes; no process-wide endpoint
mutation is allowed. Image cancellation fixtures scope scratch placement to the
generation future, not a shared global, so parallel requests cannot inherit a
directory another test will delete. Both controls are absent from ordinary builds.

Agent/server module fixtures and fresh server/CLI fixture homes copy an immutable
database snapshot built once per test process from the real migrations in memory.
The common `test-support` feature exposes the fixture without changing production
database startup. SQLite serialization captures the complete non-WAL seed;
single-connection memory fixtures deserialize private copies, while file fixtures
open independent pools with production settings. Every copy validates its history
through the production migrator; existing databases are never replaced. Custom
pool limits and connection settings stay explicit. Migration and upgrade tests
keep their real inputs, and production-executable probes keep unseeded startup.
Reusing a live database or sharing a writable pool was rejected
because either would couple tests and invalidate restart/isolation checks.

Child-server fixtures install embedded skills with a current asset manifest,
preserving tracked file hashes, rather than downloading optional assets during
unrelated tests. Production startup and asset-sync tests remain unchanged. Failure
fixtures may advertise `Retry-After: 0` when they test failure classification, not
backoff timing; they retain the real transport retries and failure counts.

The desktop trace fixture releases its deliberately unrecoverable writer through
a fixture-owned gate after observing unknown-state evidence. A destructor also
releases the gate on unwind or cancellation; an explicit stop marker and unchanged
file effects verify completion. Argv-wide process killing is not a cleanup boundary.

## Claimed approval snapshots settle on restart (ADR 0095)

A turn whose only claimed approval still exactly accounts for its merged checkpoint, with no open approval, durable shell receipt, or other in-flight framed work, is failed as outcome unknown at startup. Recovery retains checkpoints with later progress, shell or external-process markers, unfinished delegated frames, or a durable shell, and retains turns with open approvals. A consumed approval marker alone does not establish separate work. This closes the stale run left by the claim-to-launch crash window without replaying the uncertain action. Multiple claimed snapshots remain conservative until their merged provenance can be distinguished from independent in-flight work.

## Development cleanup preserves reusable test artifacts (ADR 0098)

Automatic development cleanup removes only aged, source-owned workspace orphan
units with no Cargo fingerprint. Build, test, check, Clippy and feature variants
with fingerprints remain reusable. No compilation is run to discover what to keep.
Unknown ownership, live executable/hardlink/symlink content and recent content
cause retention, not deletion. Shared caches, runtime homes and test evidence are
not part of this policy.

Managed build and measurement commands hold an execution lease until their tests
and cleanup finish. Only the coordinator holds its descriptor; build tools, test
binaries and detached daemons never inherit it. A managed entry point recognizes
only its immediate coordinator, so a descendant cannot inherit permission to skip
lease acquisition. Cargo's own lock additionally excludes compilation during deletion.
Direct Cargo/test-binary commands do not join the lease, so explicit full pruning
must not overlap them. Failed commands retain evidence and artifacts; cleanup errors
never replace the tested command's status.

Why: a build-only keep-set could discard reusable test/check artifacts and make
later checks slower. Deleting all target output after each test or enforcing an
mtime-only cache budget would create rebuild churn. Conservative orphan cleanup
trades incomplete reclamation for reuse and is not a total disk quota. Stronger
package cleanup remains explicit and separate.

## Product commands share one contract, not one receipt store (ADR 0099)

Run start/get/wait use the existing command catalog. Typed flags and inline JSON represent the same canonical arguments; result envelopes are the default, with no `--json` or positional resource ID. Config, skills and the remaining legacy CLI operations are not part of this migration.

The typed error vocabulary excludes the retired Task/Project execution codes: `task_not_found`, `task_inactive`, `task_active`, `receipt_not_found`, `unsupported_snapshot`, `session_closed`, `execution_stale` and `evidence_insufficient`. Their receipt tables were removed by ADR 0102; current Run receipts store domain data, CLI journals store requests and managed checkpoints retain status/recovery without error codes. No compatibility aliases reinterpret these failures. If an older peer still returns one, the CLI treats the unsupported response as outcome unknown (`transport_unavailable`, exit 7), not a known Task state or permission to retry work. Active `version_conflict` remains a typed failure.

The domain owns authority and receipts. Full authenticated Caller provenance reaches admission and recovery; discovery grants no rights. The request identity binds target, precondition and payload rather than changing namespaces when the target changes.

Run start returns durable admission, never completion of Run work. Its immutable receipt projects the original queued Run handle even when the Run has since failed. Get/wait read fresh observations; wait success means its actionable/terminal predicate matched, not that the Run succeeded. Deadlines and lost connections never cancel the Run. Reservation precedes enqueue and receipt completion; those separate commits leave an acknowledged uncertain window. An unfinished reservation returns unknown without enqueuing again. Automatic reconciliation and universal exactly-once execution were rejected as unsupported guarantees.

Managed literal calls retain their private canonical requests before dispatch and publish only short pending projections after compaction. Only `run.start` creates new managed intents; the removed `task.*` commands do not, but their saved evidence remains readable and subject to identity checks. The execution checkpoint owns that state, not skills or model summaries. Sibling checkpoint saves union identities and preserve newer outcomes independently of transcript generations. Terminal cleanup and conversation reset retain unresolved evidence without reviving execution. Reset still clears conversation context, but retained Run records and their history remain observable until their evidence can be reconciled. Full Access and other turns outside approval recovery use evidence-only checkpoints, never shell continuations; nested frames still refuse managed mutations. Native CLI journals canonical requests privately before sending; explicit identities enable intentional retries, while repeating a command without one is a new intent. Managed mutations still pass approval policy and run cancellation; literal waits hold no shell temp-write fence. Arbitrary shell scripts are not automatically replayable managed commands.

Why: a shared binary with two argument/output/retry contracts made agents infer whether an operation was admitted, finished or safe to retry. Moving parsing into another adapter would preserve that ambiguity and duplicate domain rules. One catalog with domain-specific owners removes those choices without replacing existing authorization or inventing a generic workflow engine.

## Development scripts require explicit destructive scope (ADR 0100)

Routine verification checks tracked generated inputs rather than rewriting them, and local builds do not upload. Destructive cleanup, shared-hook installation and additional platform scans require a separate, explicit scope. App replacement identifies the exact output bundle, not a shared product name. Clean or merged Git state does not establish task ownership.

Why: agent guidance alone did not prevent script side effects. Defaults now refuse or preview ambiguous work while preserving explicit maintenance commands. Avoid duplicate confirmations: `install` already selects shared-hook installation, and confirmed worktree disposal includes ignored files; only tracked/untracked changes additionally require force. These guards prevent accidental expansion; they are not a sandbox or proof of human approval. Worktree disposal still requires the caller to establish ownership and stopped processes. Procedures live in `docs/agents/development.md`.

## Retired decisions (ADR 0102)

Retired by ADR 0102 and removed with their modules: Workflow scripts coded with RushDino's own agent (ADR 0056), repository context from the CLI (ADR 0059), the Linux test Supervisor (ADR 0062) and Telegram group collaboration (ADR 0075). Code verification checks, delegated worktrees and the command-task commands are gone too; agents take a repository's checks from its own instructions.
