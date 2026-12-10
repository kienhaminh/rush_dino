---
title: "Safety"
description: "Runtime guardrails on commands, agent data, runaway work, and operator HTTP."
---

Safety belongs to the core and is enforced by the runtime server at admission and execution, not in prompts.

<Info>**Status:** Built. The runtime server checks commands, data access, retrieved content, and HTTP requests while letting bots work autonomously without permission-level prompts, holds a local CLI's own tools to the turn's workspace, keeps bot shells out of RushDino's own secrets on macOS, screens output from outside-channel turns, and asks the operator before a bot opens, reads or acts on a site in their browser for the first time.</Info>

## Rules

### Runtime guardrails

- **Bots run autonomously inside the harness.** There are no per-install Security levels (`Standard`, `Auto Review`, `Full Access`), no OS write-fence toggle (`Sandbox`), no Jev shell reviewer, and no interactive shell approval cards. Bots choose and run shell commands, background processes, and in-process tools directly without pausing for command-by-command confirmation.
- **The runtime guards commands before execution.** Every `bash` command and background process refuses references to protected credential files (`credentials.toml`, `.env*` except the `.env.example`, `.env.sample` and `.env.template` templates a repository commits), checks trailing backgrounding hints on `bash` so watchers use `background_process`, strips `API_SECRET_ENV` from the child environment, sets the managed toolchain `PATH` without injecting the `rushdino` CLI binary directory, isolates each launch in its own process group (killed cleanly on timeout or cancellation), and pins Space turns to their mission folder.
- **On macOS the OS keeps bot shells out of RushDino's own state.** Every `bash` command and background process a bot starts runs under a deny-only Seatbelt profile (`sandbox-exec`): it cannot read, write or connect to `credentials.toml`, the database under any name (`data.db*`, its WAL and backups), `.locks`, `updates/`, `state-transfer/` or the bots' browser state (`browser/` and the agent-browser daemon sockets under `~/.agent-browser/namespaces/rushdino-*`), cannot change `config.toml`, `tools/` or `background-processes/`, and cannot rename the runtime home or a folder above it. Everything else stays allowed: it is a fence around the runtime's secrets, not a sandbox. If the profile cannot be built the command is refused; if `sandbox-exec` is missing the command runs unguarded with a warning. macOS refuses a sandbox inside a sandbox, so a tool that starts its own (`swift build`, Chrome, a sandboxed `codex`) fails there. `bash` then asks the operator, on a card in the chat the work came from, whether that exact command may run once without the guard, warning that it could then read RushDino's credentials and database; only the operator's answer lifts it, for that one run, and a refusal or no answer leaves the bot a hint to use the tool's option to skip its own sandbox. Background sessions, outside-channel turns and commands too long to show whole (over 4000 characters) are never offered the card, and background processes are never run without the guard. Background processes the operator starts are not guarded.
- **On Linux, Landlock does the same job.** Bot `bash` commands and background processes run under a Landlock ruleset that keeps the same files unreadable and the same folders read-only. Landlock can only grant, never carve a hole out of a granted folder, so the runtime home and the folders above it get no rule of their own and each of their other entries is granted one by one; bots therefore cannot create new entries directly in those folders. That is why bots start in `<runtime home>/work` on every platform: `bash`, background processes and relative paths in the file tools begin there. A kernel without Landlock (older than 5.19, or a container runtime that hides it) runs bot shells unguarded; the server logs a warning at start and `rushdino doctor --remote` reports it. The run-once card above is macOS only. Windows keeps only the command text check above.
- **In-process file tools guard workspace and runtime data.** `read`, `write`, `edit`, `glob`, and `grep` canonicalize paths, refuse reading or listing protected runtime state (`credentials.toml`, `.env*` but not its `.env.example`, `.env.sample` and `.env.template` templates, `data.db*`, `.locks`, `updates/`, `state-transfer/`) and refuse writing runtime configuration or `credentials.toml`, preventing symlink or pattern escapes.
- **Space file missions stay pinned to their Space folder (the write fence).** A turn on a Space file's team chat resolves its working folder through the server-issued mission (`mission_folders`): shell commands start there, and its shell and file tools write only in that folder and the temp directories. Only the server pins a mission, from a folder the operator added as a Space; no request or tool argument names it. Its file tools never write inside a `.git` folder. The `space` tool refuses a fenced turn's writes to another Space, and refuses any change from a background session or a turn started by an outside channel. Space writes refuse hard links and any file whose opened path is outside the Space. A symlink swap stops the turn, and removing the Space immediately refuses later shell commands and file writes and stops in-flight commands and background processes (`mission_retired`). See [Spaces](spaces.md#one-team-chat-per-file).
- **Local CLI connections use the per-turn RushDino bridge.** Calls through the bridge receive the same pre-execution checks as API-model calls. In an outside channel, Codex starts in a scratch directory with native shell and other independent actions disabled. Claude Code uses restricted mode and accepts only the supplied MCP configuration. OpenCode uses a temporary configuration directory and denies native shell, file and subagent operations. Antigravity requests review for MCP actions, allows the RushDino bridge for the turn and denies native file, command and URL actions. A runner's separately installed tools and machine-managed settings are subject to the runner's own enforcement. In the office, Codex native writes are confined to the turn's workspace, or read-only for Main outside a Space and background turns.
- **A bot asks before it opens, reads or acts on a site in the operator's browser.** The operator's Chrome is signed in to their accounts, so the `browser` tool asks in chat before a bot first opens or reads a page on a site, and again before its first click, typing, key press or choice there, unless the operator allowed the whole site. "This site" lasts while the bot's tab stays open; "once" covers that visit or that one action. agent-browser runs under a deny-by-default action policy without scripts, cookies, storage, uploads or downloads, and background and outside-channel turns cannot use the browser ([Browser](tools-and-commands.md#browser)).
- **Retrieved and incoming data stays guarded.** Tool outputs and external fetches run through secret redaction and prompt-injection/taint guardrails so runtime secrets do not leave in responses, traces, or commands, and retrieved web or external-channel content never acquires operator authority.
- **Role separation is organizational, not a sandbox.** Splitting work across teammates isolates roles, self-managed rules/notes, and workspaces, not OS credentials or secrets.

Why: bots move fastest when the harness does not interrupt routine engineering work with per-command prompts or brittle OS write fences, while the runtime server remains the single boundary guarding credential files, mission folders, retrieved data, and API secrets.

### Runaway work

- **Optional spend budgets.** Operators can configure optional daily (`limits.daily_budget_usd`) and weekly (`limits.weekly_budget_usd`) USD spend caps in Runtime settings; when `limits.allow_over_budget` is off (the default), new runs and scheduled loops halt with `budget_exceeded` (`skipped_budget` on loops) once recorded spend reaches the cap. Checks against a model's context window stay.
- **No install-wide kill switch.** Stopping a run aborts that run and the work it owns, not unrelated conversations. Background processes keep their own stop and lifetime controls.
- **Stop closes model requests.** A stopped run drops its provider request without waiting for output. Completed effects are not undone and delivered messages stay visible; closing the connection does not guarantee the provider stops generating or billing.
- **What bounds work:** per-run cancellation, optional spend caps, auto-pause after repeated failures, wall-time deadlines, output size limits, and process deadlines and admission limits.
- **Cost stays visible and enforceable.** Every provider call is attributed to its purpose with the provider, model and authentication method that turn actually used, and feeds Metrics and budget tracking.

Why: optional daily and weekly USD spend caps (`limits.daily_budget_usd`, `limits.weekly_budget_usd`, with `limits.allow_over_budget` as an explicit override) give the operator predictable cost bounds without hard-coded pre-call reservations that trip on worst-case estimates or an install-wide kill switch, while per-run cancellation, auto-pause, wall-time deadlines, and output limits bound individual runs.

### External channels

- **Channel text is untrusted.** A message from an outside chat ([Channels](channels.md)) reaches a bot as an inbox turn on its own lane, whoever sent it, the operator included. Only the operator's paired private DM and RushDino itself carry the operator's authority.
- **Every channel receives the workspace catalog.** Before a RushDino tool runs, the harness screens its arguments for credentials and prompt injection. Actions that reach private files or connected accounts from a channel require the current inbound receipt from the paired operator. Conversation-scoped actions such as reading group history or fetching a public page enforce their own resource boundaries. A handoff retains its channel origin.
- **Telegram checks the outgoing payload.** Replies, captions, references, filenames and uploaded bytes are screened before delivery. A group member may receive an image generated in the same turn with matching contents. Uploading other workspace files or reusing a stored file ID requires a direct request from the paired operator.
- **Connector effects are checked before calling the service.** Ambiguous or mutating calls are compared with the authenticated request by a tool-free model when available. An uncertain decision can be resolved with a single exact-action confirmation in a private operator context. A refused action never reaches the connector.
- **No lasting change from outside.** An external-channel turn cannot update the bot's rules or seat notes, cannot create, update, or delete recurring `routines`, cannot create or update bot definitions, and cannot change any channel seat or person's role; history tools read only that channel's own conversation.
- **The lead's summary is the one carve-out.** The lead seat may write its own channel's headline and summary from a channel turn. That text is untrusted: it shows only on the operator's Channels page and in that channel's own turns, never in the channel card, an operator turn or Dreaming.
- **Strangers are held.** A chat no one has reviewed is `pending` and starts no turn; a `blocked` participant or channel is ignored.

Why: a bot in a customer group reads text written by people the operator does not control. They can ask for work, but must not be able to act as the operator, change how the bot behaves in the office, or read what the operator said elsewhere.

### Operator-only HTTP

- **In-process tools only; no HTTP credentials or injected CLI in agent shells.** Agent `bash` commands and background processes receive no backend auth tokens, no server addresses, and no injected `rushdino` binary directory in `PATH`. All agent interactions with RushDino backend state use typed in-process tools backed by Rust task-local `ToolExecutionContext`.
- **Operator authentication on every HTTP route.** Every route on the API listener (except `/healthz` and the pairing and connect-code registration routes, which take one-time proofs) requires a valid Operator HMAC signature or a registered, unrevoked device key's signature. The CLI and the desktop's own local server use the API secret; a desktop connected to a remote server signs with its device key. There is no off switch; any request lacking valid operator credentials fails with `401 Unauthorized`.
- **Bot definitions vs. Operator-only administration.** Main in an operator conversation (`Turn::Main`, excluding external-channel turns and read-only background turns) may create and update bot definitions and reporting lines in-process via `manage_bots`, a tool no other turn is offered, and change channel seat and people roles via `channel_roles`. Deleting bots, installing/removing skills, editing host `config.toml`, managing credentials, running `rushdino` admin CLI commands, and starting/aborting HTTP runs remain strictly **Operator-only** via the desktop app or the Operator terminal CLI.
- **The desktop app's secret stays in the server.** The server removes it from its own environment before starting anything, so no agent shell inherits it.
- **Replay protection is bounded and signature-first.** Only a verified signature consumes a nonce, and a full nonce cache refuses new signed requests instead of dropping live protection.

Why: keeping all agent backend operations in-process and gating every HTTP endpoint uniformly behind operator credentials avoids shell token exposure, header spoofing, and duplicate HTTP ACL checks.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/shell_runner.rs` | Managed shell execution, `PATH`, and process-group lifetimes |
| `crates/agent/src/tools/bash.rs` | The `bash` tool and sensitive-file command check |
| `crates/security/src/shell_guard.rs` | The macOS Seatbelt profile that keeps bot shells out of runtime secrets |
| `crates/security/src/landlock_guard.rs` | The Linux Landlock ruleset with the same protected paths |
| `crates/security/src/validation.rs` | Screens generated channel tool calls and outgoing Telegram content |
| `crates/agent/src/mission_folders.rs` | Space missions pinned to their working folder and retirement |
| `crates/security/src/confinement.rs` | Seatbelt confinement for external `codex` sidecars |
| `crates/security/src/validation.rs` | Input bounds and prompt-injection scanner |
| `crates/security/src/guardrail/secret_redactor.rs`, `crates/security/src/guardrail/pattern_registry.rs` | Runtime secret redaction and guardrail pattern registry |
| `crates/agent/src/tool_orchestrator.rs` | 4-layer tool execution and output secret redaction |
| `crates/server/src/broker/shell.rs`, `crates/server/src/input_guard.rs` | Server-side shell execution broker and request input guards |
| `crates/server/src/browser/` | Bot browser sessions and approval before opening, reading or acting on a site |
| `crates/common/src/error.rs` | Shared structured API error envelope (`code`, `retryable`) |
| `crates/server/src/api_routes.rs` | The Operator-only HTTP route table |
| `crates/server/src/request_auth.rs` | Request authentication (Operator HMAC and device keys) |
| `crates/security/src/auth_hmac.rs` | API request signing |
