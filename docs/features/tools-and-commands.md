---
title: "Tools"
description: "The small tool set an agent holds and the commands it drives RushDino with."
---

An agent holds a few tools and does everything else through the `rushdino` CLI in its shell.

<Info>**Status:** Built. Adapters that still hold rules are listed under Domain functions and adapters in [tech debt](../tech-debt.md).</Info>

## Rules

### Command catalog

- **One catalog, several adapters.** The CLI and the HTTP command API share one versioned catalog and one admission path. Help and discovery derive from the contract. A description never grants permission.
- **Scopes.** A command is `<scope>.<action>`, the same in the CLI, structured calls and traces. The catalog holds `catalog`, `system`, `machine` and `run` commands; config, skills and the other CLI operations are not catalog commands. A scope is a discovery category, not a grant: each command declares its effects and the runtime checks every target.
- **Authority comes from context.** Caller, conversation, run and capabilities derive from the authenticated execution context, never from model arguments. Logs and model text are evidence, not authority.
- **Admission is not completion.** `run start` returns durable admission of the Run, never its outcome. `get` and `wait` read fresh observations; a successful `wait` means its predicate matched, not that the Run succeeded. A deadline or lost connection never cancels the Run.
- **Stable request identity.** The same identity and payload replays its receipt; a different payload is rejected. Repeating a command without an identity is a new intent.
- **Uncertain stays unknown.** An outcome that cannot be established (an unfinished reservation, an unsupported response from a peer) is reported as unknown and is never retried automatically. Version conflicts return for re-planning.
- **One dispatcher per runtime home.** One service owns the server, so desktop and service never both dispatch. Intent and receipts persist before side effects.
- **Every command is a child span of its run.** Operations inside an external program are not individually authorized or traced.

Why: one model tool per operation grows definitions, context and round trips, and two argument, output and retry contracts in one binary make agents guess whether an operation was admitted, finished or safe to retry. Rejected: unrestricted shell as the control interface (authority would depend on shell parsing), a CLI wrapper per endpoint, automatic reconciliation, and a promise of exactly-once execution that cannot be kept.

### Harness

- **Main's tools are fixed:** `bash`, `read`, `write`, `edit`, `glob`, `grep`, `web_search`, `web_fetch`, `request_user_input`, `send_user`, `skill_search`, `skill_load`, `message_agent` and `message`, plus the operator's MCP tools. The desktop Main chat has no `message`; it speaks through `send_user`. Every schema is sent on each request; there is no tool discovery.
- **Teammates hold only the basic tools they were given,** with `bash`, `read`, `skill_search`, `skill_load` and `message_agent` always, and an operator MCP tool stays only when named. Other tool names in a definition are dropped. Background sessions hold `bash` and `read`.
- **No per-domain tools.** Everything that controls RushDino itself (teammates, runs, settings, sessions, history and memory search, images, processes) goes through `rushdino` in `bash`, including `rushdino inspect` for read-only inspection of RushDino system state, metrics, traces, and logs, which runs an agent's call as that agent. The one exception is a Space's tools, which reach only that Space's teammates. Not built.
- **The loop ends when the model returns no tool calls.** No `final_answer` or `finish` call is required. Text produced alongside tool calls stays internal; plain text is the reply only when no presentation tool succeeded in the turn.
- **The iteration limit bounds executed tool rounds.** After the last round the model may read its results and finish. A further tool request fails the run; no forced summary turns exhaustion into success, and a safety stop is not a successful answer. Messages already delivered stay visible. On operator chats with `agent.auto_recovery` enabled, the server follows up by waking Main in a separate bounded recovery turn rather than leaving only a raw error banner.
- **A response cut off by the output limit continues in the same run, a bounded number of times.** No tool in a cut-off batch executes; the model regenerates the calls, and a regenerated call identical to one already made is refused instead of risking a repeated effect or a resent message.

Why: a small, fixed tool set is easier to reason about, cheaper per turn and keeps one control surface for people and agents. The cost is that system actions go through text commands and JSON output instead of typed tool calls, and that a shell which drops its token can still act as the operator wherever it can read the operator's secret.

### Domain functions

- **Every rule is a domain function:** validation, authorization by caller, cross-entity checks, transitions, receipts and SQL.
- **Tools, HTTP routes, CLI commands and the system broker are adapters.** An adapter parses its input, resolves the caller and scope, calls one domain function and formats the result. It holds no rule.
- **An adapter never calls another adapter.** A route does not run a tool, a tool does not call a route, and the CLI talks HTTP without re-implementing a rule.
- **The caller is a domain input.** The operator passes none; an agent's call passes the caller its token was issued for, and the same rules apply whichever adapter it came through: an agent sees and acts only within its own scope.

Why: a rule attached to one adapter is lost or duplicated when another adapter needs it, so the same request would be checked less from the CLI than from a tool.

### Local CLI capabilities

- **Read-only discovery before delegation.** `GET /api/system/capabilities` and `rushdino capabilities [--json]` report installed local CLIs (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) detected by `LocalCliProbe`, alongside a compliant summary of configured LLM provider connections separating Layer A provider transports (`subscription_oauth`, `api_key`) from Layer B CLI work tools (`cli_only`).
- **Agents check presence first and keep the CLI boundary.** Coding and specialist bots (guided by the bundled `cli-delegation` skill) run `rushdino capabilities --json` before invoking `codex`, `claude`, or `agy`, never assume a binary is installed, and use `bash` for bounded runs or `rushdino process start` for long-running work.

Why: giving Main, teammates and the operator one deterministic capability report avoids ad-hoc filesystem probing, keeps credential boundaries explicit between RushDino providers and standalone CLIs, and prevents failures from assuming an unverified local tool is installed.

### Images

- **`rushdino image generate` is the only way to make an image.** It is part of the core, blocks until the image is saved under the runtime home, and returns one result.
- **Backends are local CLIs first.** Without a named backend it tries each in a fixed order, moving on only when one is unavailable or denies authentication or quota. A named backend never switches.
- **The `[local_clis]` config section says where those CLIs are;** a `[coding_agents]` section is read as the same thing.

Why: an `image` tool would be the only non-basic tool in the harness. A blocking command keeps one control surface for people and agents and needs no status or wait command.

### File tools

- **Nothing is cut silently.** `read` returns numbered lines and, for a long file, where to continue. Binary and non-UTF-8 files are refused.
- **Edits are exact and atomic.** Each edit must match exactly once unless it asks to replace all; a call's edits apply in order and write once, all or nothing. A failure names the edit and why. The result is a diff.
- **Stale writes are refused.** An `edit`, or a `write` over an existing file, is refused when the session has not read the file or the file has changed since the session last read or wrote it. A new file needs no read. Delegates sharing a conversation keep separate records, and a restart makes the agent read again.
- **Kept as found.** Line endings, a byte-order mark, the final newline and permissions are preserved. `write` never replaces a binary file.
- **Credentials files cannot be read,** and their diffs and near-match hints are withheld.

Why: a coding agent spends turns retrying edits that miss on whitespace or match twice; naming the failing edit fixes most misses in one retry, and the diff confirms the change without a re-read. Writing over a file the agent has not seen, or has seen an older version of, silently loses changes made by the operator, a delegate or the agent's own shell. Accepted cost: an agent must read a file before changing it.

### Long output

- **Clipped output keeps its start, its end and the failing lines.** When a command's output exceeds the bound, lines that report a failure and the lines after them survive from the cut middle, and every gap says how many lines it dropped.

Why: cut at the bound alone, a long build or test log loses the failure in its middle; keeping the failing lines keeps the signal without raising the bound.

### Background processes

- **The server owns them.** `rushdino process` starts, lists, reads, waits on and stops processes that outlive the `bash` call that started them.
- **Same admission as `bash`.** An agent's start is judged by the same risk check, asking in the chat of the run it works for and failing where there is none, and runs in the same workspace and fence. Owner, workspace and confinement come from the caller the token was issued for, never from the request. The operator's own starts run unconfined and unjudged.
- **Stopped with their owner.** A process stops when its lifetime ends, when the conversation or run it worked for is reset, and when the server stops. A server starting after a crash kills what the previous one left running. Processes are not durable records.
- **Visibility.** An agent sees and controls the processes it started; the operator sees all.
- **`bash` refuses to background.** A command that detaches itself is refused before it runs, with a message naming `rushdino process start`.
- **Output and count are bounded.**

Why: a coding agent that cannot keep a dev server or watcher running cannot try what it built, and backgrounding inside `bash` either dies with the call or escapes every stop and record. Reusing `bash`'s admission keeps one rule for what an agent may run and where it may write. Persisting processes in the database was rejected: they cannot outlive the server, so a durable record would only describe dead processes. Accepted cost: a shell that drops its caller token and still authenticates as the operator starts an unconfined, unjudged process.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/tool_registry.rs` | Which tools a run holds |
| `crates/agent/src/tools` | The tools |
| `crates/common/src/commands/catalog.json` | The command catalog |
| `crates/common/src/commands/contract.rs` | The command contract |
| `crates/server/src/commands` | Command execution on the server |
| `crates/cli/src/commands` | The CLI commands |
| `crates/cli/src/commands/inspect.rs` | `rushdino inspect [--list | <alias|/api/...>]` read-only endpoint inspection |
| `crates/agent/src/file_edit_ops.rs` | Exact edits and diffs |
| `crates/agent/src/file_state.rs` | What a session has read |
| `crates/agent/src/command_output.rs` | Clipping of long output |
| `crates/agent/src/background_processes.rs` | Background processes |
| `crates/agent/src/images.rs` | Image generation |
| `crates/server/src/local_cli.rs` | Local CLI binary probe (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) |
| `crates/server/src/routes/capabilities.rs` | `GET /api/system/capabilities` endpoint |
| `crates/cli/src/commands/capabilities.rs` | `rushdino capabilities [--json]` command |
