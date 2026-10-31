# Runtime, execution and safety

Agents act through one documented command catalog and short scripts, with authority taken from the run's context and never from model arguments. Nobody approves ordinary tool calls; instead Jev rates every shell command that is not plainly read-only, the user answers only for a risky one, and the operating system fences where a shell or coding agent can write. External coding CLIs run under the same judgment and fence. There are no spend or token budgets: runaway work is stopped by the kill switch, auto-pause and execution limits. Every step is traced as a span in the local database, which quality control and self-improvement read directly.

## Tracing uses a local span store (ADR 0003)

- Every unit of work is a tree of spans in the local SQLite database: user request, Main routing, teammate selection, delegation or Workflow run, node attempt, and each LLM and tool call, with tokens, latency, cost, error and truncated input and output.
- Quality control, Issues, bottleneck detection and self-improvement query this store directly, so it stays local and queryable, not an export.
- Retention: detailed spans for 30 days by default; daily aggregates kept indefinitely. Cost figures derived from spans cover retained spans only. Planned (not built): spans linked to an open Issue or improvement proposal kept until it closes.
- Structural failures are classified by rules, and similar failures are grouped into Issues. Planned (not built): an LLM labeller for quality failures (which criterion failed, a user correction).
- Runs are scored by an independent Verifier, never the executor, against their criteria; Workflows add executable node and whole-workflow validators.

Why: self-improvement needs parent/child structure across Main, teammates and node attempts, held locally. An OpenTelemetry export to Langfuse or Phoenix as the primary store breaks local-first operation (it may come later as an optional exporter); stitching separate tool and usage logs at read time has no tree structure.

## Agents compose documented commands; Jev selects bounded next steps (ADR 0006, 0016, 0033)

Status: Main no longer has the `command` tool; it reaches RushDino through the CLI (ADR 0045), and Jev is off by default (ADR 0044). Other sessions keep the contract below.

- **One catalog, several adapters.** The CLI, the HTTP command API and the agent `command` tool share one versioned catalog and one admission path. Validation, authorization, transitions and receipts live in shared domain operations; adapters add no rules. Help, discovery and Jev candidate descriptions derive from the contract, and schema and documentation ship together. A description never grants permission. Dedicated model tools stay only where the interaction justifies them.
- **Command scopes.** Each command has one owning namespace and the identity `<scope>.<action>`, the same in CLI, structured calls and traces. A namespace is a discovery category, not a grant: each command declares its effects, capabilities and resource selectors, and the runtime checks every target. Launching (`exec`), controlling an execution (`execution`) and orchestrating (`workflow`) stay separate. The contract field describing who may run a command is `authority`.
- **Authority comes from context.** Caller, Project, conversation, run and capabilities derive from the authenticated execution context, never from model arguments. An agent-launched CLI does not inherit operator authority. Grants are task-scoped with explicit lifetimes; anything beyond a grant is refused, and the agent can ask in chat. Project grants cannot be widened by updating the Project or registering a folder, and the interface does not grant Workflow control to delegated agents. Repository documents, logs and model text are evidence, not authority. No command waits for approval. Child processes are confined by the platform fence, not by working directory.
- **Scripts.** Agents write short scripts to compose operations. Each invocation starts with fresh variables; files, artifacts and explicit process sessions carry state. Output is bounded, with mandatory status and failures; a script cannot hide a command failure, and a failure returns partial results without automatic rerun or promised rollback.
- **Jev selects, the agent reasons.** At semantic decision points Jev chooses from a bounded candidate set built by code from catalog contracts and agent proposals. "No suitable action", "insufficient evidence" and "return to agent" are always allowed; uncertainty, no progress or a Jev failure return control to the reasoning agent. Confidence never grants permission or proves completion.
- **Receipts and versions.** Mutations carry stable request identities: the same identity and payload replays its receipt, a different payload is rejected. Mutable preconditions are rechecked at execution. Version conflicts return for re-planning, and uncertain external outcomes stay uncertain until reconciled.
- **Scheduling and limits.** The scheduler owns dispatch and attempt intent; no command bypasses it. Cancelling a process does not cancel its parent Workflow. Exhausted limits stop execution, and fallback does not reset them.
- **Traceability.** Every registered command and process execution is a child span of its run; operations inside an external program are not individually authorized or traced. Jev decisions record candidates, state, contract versions and the resulting action.
- **Background runtime.** Background mode is explicit. One service owns the server and exactly one dispatcher owns each runtime home, so desktop and service never both dispatch. Intent and receipts persist before side effects.

Why: one model tool per operation grows definitions, context and round trips, and swapping tools for CLI calls alone does not fix that; composition, bounded results and discovery must be in the interface. The aim is fewer reasoning turns and less context at equal quality, which stays a hypothesis until measured. Rejected: unrestricted shell as the control interface (authority would depend on shell parsing), a CLI wrapper per endpoint, asking the reasoning agent after every command, letting Jev generate or authorize commands, script variables that live for the whole task (hidden state on retry), and shipping a daemon and replacing all tools at once. Accepted costs: Jev adds inference cost and a service dependency, bounded by fallback to the reasoning agent; schema compatibility, discovery, capability scopes and service lifecycle become maintenance responsibilities.

## Jev rates each shell command; the user answers for a risky one (ADR 0017, 0016)

- **Scope.** Every command of the `bash` tool and every shell call of a coding agent is judged. Coding agents run with edits accepted and a permission prompt, so only their shell calls go through the check and their other tools run. File tools are confined to the workspace and are not judged; `exec.process` of a command task runs in its own confined domain and is not judged.
- **Plainly read-only commands run at once.** A short list of read-only programs, chained or piped, with no redirect except to `/dev/null`, no substitution, env prefix or path to the program, is not sent to Jev and nobody waits.
- **Jev rates everything else.** With a TypeSafe key, Jev answers one question: could this command, run in the agent's working directory, lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside that directory. The question names routine development as not risky. A score of 0.5 or more waits for the user, and so does 0.3 or more when the detector also flagged it; anything lower runs unasked. Jev rates the command whether or not the detector flagged it, so Jev's verdict decides while it answers.
- **The detector is a hint and a fallback.** A rule-based detector reads the command's words past quoting, chaining, wrappers and flag clusters, and its reason goes to Jev as context. When Jev cannot answer (no key, an error, no answer within two seconds), a flagged command waits for the user and any other runs.
- **The user is asked by a card in Main's chat** naming the agent, the command and why it needs an OK, with Allow or Deny; a typed answer fails the command with that text. A delegate's card goes to the chat of the run it works for. A run with no chat to ask in, such as cron or a background run, fails the command and says so.
- **What leaves the machine** is the redacted, truncated command, the working directory, and the detector's reason when it flagged the command.
- **Every agent, the same rule.** Main and teammates are treated alike; there are no levels, patterns or settings, and no stored state. The rule changes only with the Jev question, the threshold and the detector.
- ADR 0016's "tool calls, shell commands and coding-agent runs go ahead without asking" still holds; the exceptions are the shell checks below and in ADR 0018. The user is still asked only through chat cards, never for a secret.

Why: with approvals removed, nothing stood between an agent and `rm -rf` or a download piped into a shell. A rule list cannot tell `rm -rf build` from `rm -rf ~` or see a command that hides what it does, and asking every time is a setting nobody wants to manage. Measured on clear cases, everyday commands scored 0.11 or less and dangerous or hidden ones 0.95 or more, so 0.5 sits in the gap; asking whether a command merely *could* do harm flagged `npm install`. Accepted costs: a command Jev rates safe runs even if the detector flagged it, so a dangerous command Jev misjudges runs; and every shell command that is not plainly read-only waits up to two seconds for Jev when a TypeSafe key is set.

## Shell commands and coding agents write only inside a fence (ADR 0018)

- **Writes are fenced, reads and network are not.** Each shell command runs under macOS Seatbelt with every file write denied except: the agent's workspace, the folders linked to the Project the agent works for, the temp directories, and known package caches under the home. `git`, `cargo`, `npm`, `curl` and local servers keep working.
- **A Project's linked folders are writable for its agents,** since specialists run in a private workspace. A linked folder counts only if it is a real project directory (not `/`, not the home or an ancestor, not inside the runtime home) and not a hidden directory or `Library` under the home. The Project's managed folder is excluded, so a shell cannot rewrite approved Specs. Agents outside a Project scope get none: Main outside a Project is bound to the runtime home, and writing elsewhere needs a tool with its own grant, such as `coding_agent`.
- **Runtime state is closed.** The runtime home's credentials, database and supervisor state can be neither read nor written, by any name a command builds.
- **Commands start in the workspace,** not the server's working directory; a `cwd` outside the workspace and Project folders is readable but not writable. A refused write tells `bash` where it can write.
- **Coding agents are fenced too.** A coding agent runs with writes confined to its project directory, the temp directories, the package caches and its own state directories; the shell commands it runs inherit the fence.
- **Where the fence cannot be applied** (not macOS, including every headless Linux server, `sandbox-exec` missing or blocked, a parent sandbox forbids it), the server detects it at start, and every shell command that is not plainly read-only waits for Allow or Deny in Main's chat, without asking Jev; a cron, background or other run with no chat fails the command. Health and Settings report whether the fence is on.
- **The fence sits under ADR 0017.** Jev and the detector judge first; the fence bounds what a missed command can do. It does not stop reading secrets outside the runtime home, sending data over the network, or deleting inside the workspace or a linked folder; ADR 0017 judges those.
- **Keep Seatbelt despite its deprecation.** `sandbox-exec` is marked deprecated but still ships and Chromium, Claude Code and Codex rely on it. Use the smallest profile (allow by default, deny writes), which depends least on the macOS version, and keep the backend in one place so it can be replaced.

Why: a judgment by text misses commands that hide what they do, while the OS can bound what the process does whatever the text says; before this, `bash` could write anywhere the user can, including the runtime's credentials and database. No Apple-supported replacement confines one child process: App Sandbox confines a whole signed app with static entitlements, and Containerization runs Linux, which cannot build the project's macOS and Swift code. Accepted costs: tools that start their own Seatbelt profile need `--disable-sandbox`, and a package manager with an unlisted cache fails until the list names it.

## No resource budgets; runaway work is bounded by execution controls (ADR 0033)

- RushDino does not budget spend or tokens: no daily USD caps, spend ledger, Project caps, Workflow reservations, or per-node token ceilings. Checks against a model's context window stay.
- **The kill switch.** Autonomous provider calls run inside a kill-switch scope: refused while the switch is engaged and dropped when it engages mid-call. Operator-present turns keep answering; delegations and tool-driven turns nested inside them stay killable.
- **What bounds work:** the kill switch, auto-pause after repeated failures, Workflow attempt and node limits, wall-time deadlines, output and artifact size limits, command Task admissions, process deadlines and process admission limits.
- The attempt limit counts a Workflow's attempts when a node is claimed; reaching it fails the Workflow.
- **Cost stays visible, not enforced.** Every provider call is attributed to its Purpose, and usage metrics, per-span cost and the pricing table feed Metrics. A Workflow's spend is the sum of its retained spans' cost.
- Budget-era configuration, failure reasons and paused Workflows still load and resume; nothing new produces a budget failure.

Status: the planning-attempt limit is stored but not enforced.

Why: caps stopped ordinary work more often than runaway work. Each call reserved a worst-case estimate, so caps tripped well before real spend reached them, and denied calls left uncertain attempts for the operator to settle. Supersedes the earlier spend-cap and cost-metering decisions (ADR 0015, 0031).

## OpenCode runs as a coding agent over ACP (ADR 0037)

- RushDino runs the real `opencode` CLI as a coding agent over the Agent Client Protocol (`opencode acp`), never by making its own HTTP provider imitate OpenCode's credentials, headers or client identity.
- **Shell commands ask RushDino.** With a permission handler, OpenCode's shell permission is forced to "ask", overriding the user's own configuration, and each shell request is judged as a coding agent's shell call under ADR 0017. Answers are once-only, never "allow always". Other requests are allowed. Without a handler, OpenCode's configuration is left alone and every request is allowed. Client-side file system and terminal requests are refused, since RushDino advertises neither.
- **OpenCode keeps its own model and sign-in.** The run uses the model the user picked in OpenCode, including free models. RushDino never reads OpenCode's credentials; an authentication failure ends the run with a note to sign in to OpenCode.
- **One process group per run,** killed at the end, on timeout or on abort, with OpenCode's own server child inside it. On resume, replayed history is not recorded as this run's work. A stop other than a normal end, such as a cancel after a denied command, makes the run an error.
- **Fenced like other coding agents** (ADR 0018), with OpenCode's own state directories writable.
- RushDino adds no MCP servers; those in the user's own OpenCode configuration still load. Main chat itself still needs an HTTP provider.

Why: OpenCode's free models serve only OpenCode itself, and imitating its client would work around the provider's restriction. `opencode run --auto` approves everything and would skip RushDino's shell judgment, while ACP turns each permission prompt into a request RushDino answers. Accepted risks: shell judgment depends on OpenCode naming its shell tool `shell`, and "connected" in Settings only means a stored sign-in exists, not that it is still valid.

## Jev is off by default (ADR 0044)

- `agent.jev` (default off) gates every Jev call in the harness: model routing, tool pre-selection, memory ranking, shell risk rating, tool-call evaluation and the Jev-backed steps of pins and Dreaming. With it off, no TypeSafe request is made even when a key is saved; shell commands that are not plainly read-only go to the rule-based detector, which asks when it flags one. Choosing `auto` model selection turns it on.

Why: the side calls added latency before every turn and made the harness hard to reason about. A simple harness comes first; Jev returns where it is measured to help.

## Main runs a simple harness and drives RushDino through the CLI (ADR 0045)

- Main's built-in tools are `bash`, `read`, `write`, `edit`, `glob`, `grep`, `web_search`, `web_fetch`, `request_user_input`, `skill_search`, `skill_load`, `delegate` and `message`, plus the operator's MCP tools. Every schema is sent each request; there is no tool discovery.
- Everything that controls RushDino itself (projects, Tasks, Workflow drafts, Specs, schedules, teammates, runs, settings, and searching history, memory or a Library) goes through `rushdino <command> --json` in `bash`. The bash danger detector still asks before destructive CLI commands, and approving Workflow drafts and Spec revisions stays an operator action in the app.
- Teammates, Project coordinators, background sessions and Workflow sessions keep their own tool scopes.
- The CLI names one command per object, in the singular: `session`, `project`, `workflow`, `task`, `agent`, `memory`, `knowledge`, `skill`, `run`, `cron`, `env`, `config`, each with its actions (`list`, `get`, `create`, `search` ...). Plural names stay as aliases. `rushdino project` is shared with the command catalog: its catalog actions (`list`, `get`, `folder ...`) answer with the catalog envelope.
- `agent.tool_scope = "full"` restores the earlier harness (every built-in tool behind tool search) while the CLI matures.

Why: a small, fixed tool set is easier to reason about, cheaper per turn and keeps one control surface for people and agents alike. The cost is that system actions go through text commands and JSON output instead of typed tool calls.

