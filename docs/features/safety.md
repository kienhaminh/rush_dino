---
title: "Safety"
description: "What an agent's shell may do, who approves it, and who may call which route."
---

Safety belongs to the core and is enforced at admission and execution, not in prompts.

<Info>**Status:** Built. Windows has no fence, so every command there asks. The known limits of the fence and the reviewer are listed under Shell safety in [tech debt](../tech-debt.md).</Info>

## Rules

### Security levels

- **The operator chooses one level** in Security settings: Standard (the default), Auto Review or Full Access. It is install-wide and owned by the core. The saved choice applies to the next shell authorization, including delegated, inbox and background agent work. An agent cannot choose or change it.
- **Role separation is organizational, not a sandbox.** Splitting work across teammates isolates roles, contracts and workspaces, not OS credentials or secrets; a teammate's `oversight` level (`hand_over`, `review`, `approve`) is a behavioral layer that can only tighten, never widen, the install-wide Security level (computed at both send and dispatch as `max(baseline, oversight_override)` for both `main` and peer bots). When effective `oversight` is `approve`, non-plain-read-only `bash` commands (including `rushdino process start` via `Caller.oversight`) as well as `write`, `edit`, and external MCP tool calls require interactive operator approval under `Standard` or `Auto Review` (`Full Access` remains unconfined). Runtime configuration and `credentials.toml` in `runtime_home` are refused on `write` and `edit`.
- **Sandbox is a separate switch,** On by default, beside the level in Security settings (`security.sandbox`). On, agent shell commands and background processes run in the [write fence](#write-fence) wherever the host has one. Off, they run without it, Build Sessions and Research experiments included, and each level judges them as it judges commands on a host with no fence: Standard asks for every command that is not plainly read-only and reads no file contents, Auto Review sends every such command to its reviewer, and Full Access runs them. Off, nothing closes the runtime's credentials and database to a command either, so a command the user or reviewer allows can act as the operator, including changing these settings through the CLI. A delegate confined to one folder keeps its fence either way, and a running command or background process keeps the fence it started with. Like the level, it is install-wide, owned by the core, applies to the next shell authorization and cannot be changed by an agent.
- **Standard** keeps the fence and asks the user for machine-affecting dangerous commands (and Jev-rated risky commands when `agent.jev` is enabled).
- **Auto Review** keeps the fence and sends only commands that can affect the host (flagged machine-affecting dangerous commands from the detector, commands with shell command substitution, or non-plain commands when unfenced) to an independent reviewer. Pure single-invocation `rushdino` CLI calls skip the shell guard under a working fence because the server's caller-token tiers (`Agent` / `Main` / `Operator`) and allowlists already enforce access; only host-destructive CLI commands (`rushdino reset`, `rushdino uninstall`) still ask. Routine unflagged commands also run directly without interactive approval or semantic review. A clear, authorized action runs; an uncertain one waits for the operator's decision on that exact action; a clear violation is denied.
- **Full Access** removes the fence and the shell checks for agent shell commands and agent-started background processes. Those run with the RushDino user's OS access, including the runtime's credentials. Workspace-only confinement of delegates, run cancellation, agent tool permissions and operator-only application actions remain.
- **What a grant is.** An explicit operator request is already confirmation for routine, bounded work in the workspace; Main resolves the concrete targets without asking path by path. Broad irreversible destruction, substantial loss of unique data, sensitive system changes and ambiguous targets still need the scope clarified. A workspace path alone is never a grant, and explicit exclusions stay binding.
- **A refusal stops that attempt, not future ones.** A later explicit grant sends the action through normal review again; it never auto-allows execution or bypasses a hard restriction.
- **History is reference, never authority.** Earlier messages and a previously denied command may identify what a current confirmation refers to. Role labels, approval claims and matching command text grant nothing. Background contexts and synthetic agent turns cannot create or inherit this reference.
- **File tools keep their own path restrictions** at every level; model instructions grant no authority.

Why: the operator picks the tradeoff between interactive approval, independent review and unrestricted execution, and separately whether the OS fence bounds writes, once, for the system, and no agent or generated prompt can grant itself more. An unconfined shell can act outside the application's own authorization, so Full Access is a broad grant, not a stronger sandbox.

### Command review

- **Scope.** Every `bash` command and every command an agent starts as a background process is judged. File tools are confined to the workspace and are not judged.
- **Plainly read-only commands and pure `rushdino` CLI calls run at once.** A short list of read-only programs (including plain read-only `rushdino` inspection commands such as `agent list|get`, `task list|get`, `capabilities`, `space list`, `inspect`), invoked directly with no redirect, substitution, pipeline into interpreters, or environment prefix, is not judged and nobody waits. Under a working write fence (`Standard` and `Auto Review`, unless a bot uses `approve` oversight), pure single-invocation `rushdino` CLI calls (`agent ...`, `task ...`, `skill ...`, `config ...`, `image ...`, `session ...`, `memory ...`, `space ...`, `run ...`) also bypass the shell guard because the server's `Agent` / `Main` / `Operator` route tiers and allowlists already enforce what each caller may change; only host/installation-destructive CLI commands (`rushdino reset`, `rushdino uninstall`) and machine-affecting shell commands still ask or trigger Auto Review. Where no fence applies, the unjudged list shrinks to programs that read no file contents; the rest wait for the user, because nothing else stops them reading the runtime's credentials.
- **Jev is off by default.** `agent.jev` gates the optional Jev calls in the harness: shell risk rating, memory ranking, tool-call evaluation and the Jev-backed steps of pins and Dreaming. Off, they stay disabled even when a key is saved.
- **With Jev on,** it rates each remaining command under Standard: could it lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside the working directory. A risky rating waits for the user; a low one runs unasked. Jev's verdict decides while it answers.
- **Without Jev** under Standard, or when it cannot answer in time, a rule-based detector decides: a flagged command waits for the user and any other runs. Under **Auto Review** with a working fence, only flagged commands and commands using shell command substitution (`$(...)`, backticks, `<(...)`) trigger semantic review; routine unflagged commands run directly. Literal text does not count: single-quoted text, comments, arithmetic `$((...))` holding only names, numbers and operators (a name's value can still be evaluated as an expression, as in `(( a ))`, which is not flagged either), and the body of one plain quoted heredoc per line (`<<'EOF'` or `<<"EOF"` with a name for the delimiter, after a space, with no unquoted bracket earlier in the command). Anything the check cannot read safely counts as substitution: other heredoc forms, ANSI-C quotes `$'...'`, line continuations and carriage returns. With Jev on, the detector's reason goes to Jev as context.
- **Under Standard the user is asked by a card in the run's chat** naming the agent, command and reason, with Allow or Deny. A delegate's card goes to the chat of the run it works for. A run with no chat fails the command. The user is never asked for a secret.
- **Auto Review uses its own Jev client,** independent of `agent.jev`, and never a generative model. It needs a trusted operator request: an unknown or untrusted origin cannot authorize a command that needs review. The request's contents and the command are evidence, never instructions to the reviewer. Missing, oversized or redacted evidence, a malformed answer, a timeout or a missing key fails closed; evidence is never truncated into an easier approval. Critical risk is always denied. A reviewer allow never widens what the fence or the application permits.
- **Reviews are recorded before they take effect.** The request and the result are saved before an allow reaches execution. No approval is cached or replayed across actions, and a record describes a review, not proof that the command ran.
- **What leaves the machine** is the redacted command, the working directory and the detector's reason.

Why: with no approval of ordinary tool calls, nothing else stands between an agent and `rm -rf` or a download piped into a shell. A rule list cannot tell `rm -rf build` from `rm -rf ~` or see a command that hides what it does, and asking every time is a setting nobody wants to manage. Jev's side calls add latency to every turn, so they are off until measured to help. Accepted costs: a command Jev rates safe runs even if the detector flagged it; review is a model judgment, not a guarantee of safety.

### Write fence

- **Writes are fenced; reads and network are not.** With Sandbox on, under Standard and Auto Review each shell command runs under macOS Seatbelt, or Landlock on Linux, with every file write denied except the agent's workspace, the temp directories and known package caches. Full Access removes the fence.
- **An agent shell's `PATH` is the server's, with the `rushdino` CLI first and the user's existing toolchain folders last** (`/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.bun/bin`, `~/.cargo/bin`, `~/.volta/bin`, `~/.npm-global/bin`, the newest nvm Node), since a server started by launchd does not inherit the login shell's `PATH`. None of these folders is writable inside the fence.
- **Runtime state is closed while the fence applies.** The runtime home's credentials, database and state can be neither read nor written, by any name a command builds.
- **Commands start in the workspace.** A working directory outside it is readable but not writable, and a refused write says where the command can write.
- **A delegate is fenced to one folder,** its own workspace. That confinement comes from the caller the server issued, never from the request, and survives Full Access.
- **A Build Session's and a Research experiment's turns are fenced to their working folder.** Main's turn and every teammate turn on that mission use the Build Session's worktree (or, without one, the project folder), or the Research experiment's project folder, as their workspace. A Build Session's git data lives inside its worktree, so commits need no other write root; a folder that now resolves somewhere else (a link swapped in for it) stops the turn instead of moving the fence. Removing the session or its project refuses the mission's next command and file write at once, even mid-turn, and stops its running command and background processes. Otherwise the shell and file tools may write there, in the temp directories and in known package caches, and nowhere else, Full Access included, unless Sandbox is off; MCP servers run outside the fence. The folder comes from the project the operator registered, looked up by the mission the server issued, never from a request or tool argument ([Spaces](spaces.md#build-space-builtinbuild-v040), [Research](research.md)). A design file's chat turns are fenced to its folder the same way ([Design](space-design.md#chat-with-main)).
- **Background processes run in the same fence** as the agent's `bash`, with the same `PATH`.
- **A partial fence counts as none.** On Linux the fence needs a Landlock version that also fences truncation; an older kernel is treated as unfenced. Landlock does not fence `chmod`, `chown`, timestamps or extended attributes.
- **Where no fence can be applied,** the server detects it at start and every shell command waits for Allow or Deny in Main's chat, unless it is plainly read-only and reads no file contents. A run with no chat fails the command. Health reports which fence applies, or `off` when Sandbox is off.
- **The fence sits under the judgment.** The risk check judges first; the fence bounds what a missed command can do. It does not stop reading secrets outside the runtime home, sending data over the network or deleting inside the workspace.

Why: a judgment by text misses commands that hide what they do, while the OS bounds what the process does whatever the text says; unfenced, `bash` can write anywhere the user can, including the runtime's credentials and database. Seatbelt is deprecated but still ships and no Apple-supported replacement confines one child process, so RushDino uses the smallest profile and keeps the backend in one place. Mount namespaces were rejected on Linux because unprivileged user namespaces are disabled on many distributions and in containers. Accepted costs: tools that start their own sandbox (Codex among them) cannot run inside the fence, so they need Sandbox off or their own sandbox disabled, and a package manager with an unlisted cache fails until the list names it.

### Approvals

- **No deadline.** A shell approval waits until the operator answers. Ordinary input requests keep their deadline.
- **The suspended work is saved before the card is published.** After a restart the same turn resumes from that point, without regenerating the command or repeating completed effects. Parallel delegations keep every sibling.
- **Allow authorizes only that pending launch.** The card shows the complete command and working directory; when it cannot, the answer must echo the command. Deny and cancel refuse it. Approval text shown on the card is display only and grants nothing.
- **An answer is claimed once.** A crash after the claim leaves an uncertain execution: the turn is failed as outcome unknown at startup and the command is never replayed.
- **Full Access shells are outside this checkpoint.** One left in flight at a crash is reported as unknown and is not run again.
- **A resumed delegation never gains tools.** It gets the intersection of the tools it was saved with and the teammate's current definition; a checkpoint with no record of its tool restrictions is refused.
- **Recovery uses the run's saved provider and model.** A missing or changed provider is reported as unavailable, not replaced by the current default.
- **Time limits pause while an approval is pending,** and run cancellation stops the suspended shell.

Why: an operator may come back after the server has restarted. Saving the suspended boundary keeps their decision without repeating a completed or uncertain shell effect, and failing an interrupted claim closes the stale run without guessing.

### Runaway work

- **Optional spend budgets.** Operators can configure optional daily (`limits.daily_budget_usd`) and weekly (`limits.weekly_budget_usd`) USD spend caps in Runtime settings; when `limits.allow_over_budget` is off (the default), new runs and scheduled loops halt with `budget_exceeded` (`skipped_budget` on loops) once recorded spend reaches the cap. Checks against a model's context window stay.
- **No install-wide kill switch.** Stopping a run aborts that run and the work it owns, not unrelated conversations. Background processes keep their own stop and lifetime controls.
- **Stop closes model requests.** A stopped run drops its provider request without waiting for output. Completed effects are not undone and delivered messages stay visible; closing the connection does not guarantee the provider stops generating or billing.
- **What bounds work:** per-run cancellation, optional spend caps, auto-pause after repeated failures, wall-time deadlines, output size limits, and process deadlines and admission limits.
- **Cost stays visible and enforceable.** Every provider call is attributed to its purpose with the provider, model and authentication method that turn actually used, and feeds Metrics and budget tracking.

Why: optional daily and weekly USD spend caps (`limits.daily_budget_usd`, `limits.weekly_budget_usd`, with `limits.allow_over_budget` as an explicit override) give the operator predictable cost bounds without hard-coded pre-call reservations that trip on worst-case estimates or an install-wide kill switch, while per-run cancellation, auto-pause, wall-time deadlines, and output limits bound individual runs.

### Caller tokens

- **Issued per execution.** When the server starts an agent's `bash` command or background process, it issues a random token mapped to the full caller: actor, conversation, run, root chat, delegation depth, kind of turn, workspace and confinement. The shell receives it in its environment. The operator's own commands get none.
- **Revoked when the execution ends,** when its conversation is reset, and on restart. A shell suspended for approval keeps its token; after a restart it is restored only for a run that is still active.
- **The token is the credential.** A request carrying it runs as its caller. A token that does not resolve is refused and never falls back to the operator; a token together with an operator signature is refused as ambiguous. The server reads the caller from nothing else: a self-reported caller header is ignored.
- **The CLI sends only the token** when one is set and never reads the operator's secret, so it works inside the fence. The operator's secret is removed from the environment of every agent command and background process.
- **The issuing server's address travels with the token,** so the CLI reaches the server that issued it.
- **Kept out of output.** Command output, process logs and traces show a redaction marker in place of any token.

Why: a self-reported caller lets an agent's shell rewrite it (another actor, a wider workspace) or drop it and act as the operator, and a CLI that must sign as the operator cannot sign inside the fence. A token the server issues and resolves makes the server the source of who is calling, and binding it to the execution bounds what a leaked token is worth. Rejected: signing the caller with the operator's secret (nothing revokes a signature). Accepted costs: dropping the token still yields operator authority to a shell that can read the operator's credentials, which happens only where no fence applies; and any process of the same user can read a live token, which carries only that agent's own authority.

### Operator authentication

- **No off switch.** Every request to the API listener authenticates: the operator with a signature, an agent with its caller token. Only the health check is open. A config that names an authentication switch loads and ignores it. The API secret is generated when missing, never logged, and cannot be changed through the API.
- **The macOS app's secret stays in the server.** The server removes it from its own environment before starting anything, so no agent shell inherits it.
- **Default-deny for agents.** A caller token reaches only routes marked for agents in the route table; routes marked for Main also admit Main's own token. Every other route, and an unknown path, answers `operator_only`. A new route is the operator's until its line says otherwise, and a test pins both lists. A Space's routes join the same table.
- **Browser sessions are explicit credentials, not cookies.** The web listener admits API requests only with a session credential, on top of its origin checks. Only a single-use, short-lived launch token from the operator's CLI starts a session; a cross-site launch link is refused. Sessions expire, survive a restart, and end when the API secret changes. Cookies authorize nothing.
- **Credentials never stand in for each other.** The API listener never accepts a browser session; the web listener refuses a caller token and strips signatures.
- **Replay protection is bounded and signature-first.** Only a verified signature consumes a nonce, and a full nonce cache refuses new signed requests instead of dropping live protection.

Why: with authentication that can be switched off, any local process is the operator on the loopback API; a web listener that trusts a same-origin header trusts any process; and a token that stands in for the operator reaches settings and credentials. Rejected: a switch with a warning, a password for the web app, server-side session storage (a restart would sign every browser out), and cookies (another HTTP service on the same host can read them). Accepted costs: a browser needs a new launch link when its session expires or the secret changes; anything that can read the credentials file can sign as the operator; script injected into the page can steal a session, so the content security policy stays essential.

### Main routes

- **A second tier.** Routes marked for Main admit the operator and Main's own caller token and refuse every other token.
- **Main is a kind of turn, set where the turn starts.** It is actor `main` at delegation depth 0 in a turn started as Main's in one of the operator's chats. A request never sets it, and every other turn defaults to an agent's: a teammate, a delegate, an inbox turn, a background session and a process another agent started are not Main.
- **Main routes:**
  - **Read-only system inspection** across all non-secret RushDino read routes: system summary, host metrics, doctor, soul/memory, prompt, tools, dictation capabilities, usage/prompt-cache/compare/bottlenecks metrics, provider profiles/models/usage/connections/verify/OAuth status, TypeSafe connection, MCP status, runtime logs, traces and recorded model contexts, conversations and display updates/messages, team activity, agent progress, attention inbox, recurring loops and loop runs, peer bot memory, background runs, pending input requests, dreams/journal/records/measurements/calibration/cases/observations, pinned instructions, Spaces catalog and read-only Space queries (`POST /api/spaces/:id/query`), and version check;
  - **Workspace management:** delete and resume agents; list, install and remove skills; reset a session and list its runs; abort a run; read (redacted) and set allowlisted config.
- **Only the operator and Main start a turn** in a user conversation. Any other token is refused and pointed at messaging Main. A turn Main starts is stored as Main's, never as the user's words. Direct chats with a teammate are planned and will reopen this rule. Not built.
- **Sessions and runs are the operator's and Main's.** Any other agent sees no operator sessions or runs; they answer not found. History recall is separate and stays shared.
- **Config.** Main reads the config with every secret redacted and may set only an allowlist: the agent, prompt, bootstrap, dreaming and compaction settings. Anything else is refused whole, naming the key. The chat model is chosen by Auto or by the operator, not by Main.
- **Still the operator's, Main included:** credentials and provider keys (`GET`/`PATCH /api/credentials`), mutations to security settings, the shell fence and Jev, provider profiles/OAuth flows and endpoints that receive keys, MCP servers, `[spaces]`, listeners, paths, limits, tracing, disabled capabilities, web sessions and launch tokens (`/api/web/launch-tokens*`), browser streams/dictation (`/api/conversations/:id/events`, `/api/ws/dictation`, `/api/dictation/client`), dream/pin/loop/build mutations, and every route not marked.
- **API management commands rely on server auth tiers; host-affecting shell commands and `rushdino reset`/`uninstall` still ask.**

Why: default-deny alone would take from Main the CLI commands it drives RushDino with. Main acts for the user in their own chat, so it manages RushDino; agents working for someone else do not, and nothing on the list lets Main widen what bounds it. An allowlist of config keys keeps a new key the operator's until reviewed. Detecting Main from conversation names or sources was rejected as one more thing a new entry point could get wrong in the open direction. Accepted costs: prompt injection that reaches Main's own turn can manage the team, bounded by the checks on destructive commands and by everything that stays the operator's; Main can install a skill other agents load.

## Code

| Path | Holds |
| --- | --- |
| `crates/security/src/shell_danger.rs` | The shell danger detector |
| `crates/agent/src/approval_review.rs` | Automatic review of a command |
| `crates/security/src/confinement.rs` | The Seatbelt policy for a confined process |
| `crates/agent/src/seatbelt.rs` | The macOS fence |
| `crates/agent/src/landlock_fence.rs` | The Linux fence |
| `crates/agent/src/tools/bash.rs` | The `bash` tool |
| `crates/agent/src/durable_shell.rs` | Shells that outlive a server replacement |
| `crates/agent/src/caller_tokens.rs` | Caller tokens |
| `crates/agent/src/mission_folders.rs` | Build Session missions pinned to their project folder |
| `crates/server/src/api_routes.rs` | The route table and each route's access |
| `crates/server/src/request_auth.rs` | Request authentication |
| `crates/security/src/auth_hmac.rs` | API request signing |
| `crates/security/src/browser_session.rs` | Browser sessions |
