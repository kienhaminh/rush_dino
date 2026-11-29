---
title: "Safety"
description: "What an agent's shell may do, who approves it, and who may call which route."
---

Safety belongs to the core and is enforced at admission and execution, not in prompts.

<Info>**Status:** Built. Windows has no fence, so every command there asks. The known limits of the fence and the reviewer are listed under Shell safety in [tech debt](../tech-debt.md).</Info>

## Rules

### Security levels

- **The operator chooses one level** in Security settings: Standard (the default), Auto Review or Full Access. It is install-wide and owned by the core. The saved choice applies to the next shell authorization, including delegated, inbox and background agent work. An agent cannot choose or change it.
- **Role separation is organizational, not a sandbox.** Splitting work across teammates isolates roles, self-managed rules/notes, and workspaces, not OS credentials or secrets. The host control boundary (install-wide Security level, OS write fence, protected runtime state, path restrictions, and spend/run limits) guards the machine and system; inside that boundary, every bot runs autonomously without per-bot oversight gates. Runtime configuration and `credentials.toml` in `runtime_home` are refused on `write` and `edit`.
- **Sandbox is a separate switch,** On by default, beside the level in Security settings (`security.sandbox`). On, agent shell commands and background processes run in the [write fence](#write-fence) wherever the host has one. Off, they run without it, Build Sessions and Research experiments included, while Standard and Auto Review continue judging commands with the danger detector and credential-file blocks (asking or reviewing only host/external dangerous commands while routine workspace commands keep running) and Full Access runs them. On a host where no OS fence can be applied at all (for example Windows or Linux before 6.2), every non-plain-read-only command that can read file contents still asks. A delegate confined to one folder keeps its fence either way, and a running command or background process keeps the fence it started with. Like the level, it is install-wide, owned by the core, applies to the next shell authorization and cannot be changed by an agent.
- **Standard** keeps the fence and asks the user for machine-affecting dangerous commands (and Jev-rated risky commands when `agent.jev` is enabled).
- **Auto Review** keeps the fence and sends only commands that can affect the host (flagged machine-affecting dangerous commands from the detector, commands with shell command substitution, or non-plain commands when unfenced) to an independent reviewer. Routine unflagged commands run directly without interactive approval or semantic review. A clear, authorized action runs; an uncertain one waits for the operator's decision on that exact action; a clear violation is denied.
- **Full Access** removes the fence and the shell checks for agent shell commands and agent-started background processes. Those run with the RushDino user's OS access, including the runtime's credentials. Workspace-only confinement of delegates, run cancellation, agent tool permissions and operator-only application actions remain.
- **What a grant is.** An explicit operator request is already confirmation for routine, bounded work in the workspace; Main resolves the concrete targets without asking path by path. Broad irreversible destruction, substantial loss of unique data, sensitive system changes and ambiguous targets still need the scope clarified. A workspace path alone is never a grant, and explicit exclusions stay binding.
- **A refusal stops that attempt, not future ones.** A later explicit grant sends the action through normal review again; it never auto-allows execution or bypasses a hard restriction.
- **History is reference, never authority.** Earlier messages and a previously denied command may identify what a current confirmation refers to. Role labels, approval claims and matching command text grant nothing. Background contexts and synthetic agent turns cannot create or inherit this reference.
- **File tools keep their own path restrictions** at every level; model instructions grant no authority. In-process file tools (`read`, `grep`, `glob`) canonicalize paths before checking credential files and block reading or listing protected runtime state (`credentials.toml`, `.env*`, `data.db*`, `.locks`), preventing symlink or `grep` escapes.

Why: the operator picks the tradeoff between interactive approval, independent review and unrestricted execution, and separately whether the OS fence bounds writes, once, for the system, and no agent or generated prompt can grant itself more. An unconfined shell can act outside the application's own authorization, so Full Access is a broad grant, not a stronger sandbox.

### Command review

- **Scope.** Every `bash` command and every command an agent starts as a background process is judged. In-process backend tools (`read`, `write`, `edit`, `glob`, `grep`, `team_tasks`, `memory`, `routines`, `capabilities`, `list_spaces`, enabled per-Space tools such as `build_space`, `research_space`, `office_space`, and `design_space`, and `generate_image`) enforce their own domain and path rules inside Rust without shell access.
- **Plainly read-only commands run at once.** A short list of read-only programs (`ls`, `pwd`, `cat`, `git status`, etc.), invoked directly with no redirect, substitution, pipeline into interpreters, or environment prefix, is not judged and nobody waits. Where no fence applies, the unjudged list shrinks to programs that read no file contents; the rest wait for the user, because nothing else stops them reading the runtime's credentials.
- **Jev is off by default.** `agent.jev` gates the optional Jev calls in the harness: shell risk rating, memory ranking, tool-call evaluation and the Jev-backed steps of pins and Dreaming. Off, they stay disabled even when a key is saved.
- **With Jev on,** it rates each remaining command under Standard: could it lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside the working directory. A risky rating waits for the user; a low one runs unasked. Jev's verdict decides while it answers.
- **Workspace-scoped routine commands run autonomously.** Inside the active workspace, recursive cleanup targeting only subpaths strictly inside the workspace (`rm -rf dist`, `find ./tmp -delete`) runs without asking; `rm -rf` targeting outside the workspace, the workspace root itself, `..`, `~`, `/` or unexpanded variables still asks or triggers Auto Review. Inside a pinned Build or Research worktree, local git cleanup (`git reset --hard`, `git clean -f`, `git branch -D`) also runs without asking; remote history rewrites (`git push --force`, `--delete`), privilege escalation (`sudo`/`su`/`doas`), machine controls, keychain/app controls, downloaded shell execution (`curl ... | sh`), uploads/remote shells (`ssh`, `scp`, `nc`), sensitive host paths (`~/.ssh`, `~/.aws`, etc.), and `rushdino reset`/`uninstall` always ask or trigger Auto Review.
- **Without Jev** under Standard, or when it cannot answer in time, a rule-based detector decides: a flagged command waits for the user and any other runs. Under **Auto Review** with a working fence (or Sandbox switched off on a fence-capable host), only flagged commands and commands using shell command substitution (`$(...)`, backticks, `<(...)`) trigger semantic review; routine unflagged commands run directly. Literal text does not count: single-quoted text, comments, arithmetic `$((...))` holding only names, numbers and operators (a name's value can still be evaluated as an expression, as in `(( a ))`, which is not flagged either), line continuations (`\` followed by newline), and the body of one plain quoted heredoc per line (`<<'EOF'` or `<<"EOF"` with a name for the delimiter, after a space, with no unquoted bracket earlier in the command). Anything the check cannot read safely counts as substitution: other heredoc forms, ANSI-C quotes `$'...'`, and carriage returns. With Jev on, the detector's reason goes to Jev as context.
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
- **Allow authorizes only that pending launch; Allow for this session remembers that category for the conversation.** The card shows the complete command and working directory; when it cannot, the answer must echo the command (for both `Allow` and `Allow for this session`). `Allow for this session` stores an in-memory grant for that approval category in the current conversation (cleared on session reset or server restart) so repeated actions in one session do not keep prompting. Deny and cancel refuse it. Approval text shown on the card is display only and grants nothing.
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

### External channels

- **Channel text is untrusted.** A message from an outside chat ([Channels](channels.md)) reaches a bot as an inbox turn with `permission_verified` false, whoever sent it, the operator included. Only the operator's paired private DM and RushDino itself carry the operator's authority.
- **Same boundary, no operator grant.** A channel turn runs the bot's own tools under the install's Security level and Sandbox. Under Auto Review its commands that need review are refused, because no trusted operator request stands behind them; under Standard a command that asks waits for Allow or Deny in the channel's conversation in RushDino, never in the outside chat.
- **No lasting change from outside.** A channel turn cannot update the bot's rules or seat notes, and history tools read only that channel's own conversation.
- **Strangers are held.** A chat no one has reviewed is `pending` and starts no turn; a `blocked` participant or channel is ignored.

Why: a bot in a customer group reads text written by people the operator does not control. They can ask for work, but must not be able to speak as the operator, approve the bot's commands, change how the bot behaves in the office, or read what the operator said elsewhere.

### Operator-only HTTP

- **In-process tools only; no HTTP credentials in agent shells.** Agent `bash` commands and background processes receive no backend auth tokens or server addresses. All agent interactions with RushDino backend state use typed in-process tools backed by Rust task-local `ToolExecutionContext`.
- **Operator authentication on every HTTP route.** Every route on the API listener (except `/healthz`) requires either a valid Operator HMAC signature or an authenticated Web UI browser session. There is no off switch; any request lacking valid operator credentials fails with `401 Unauthorized`.
- **Admin mutations stay Operator-only.** Creating/updating/deleting bots, installing/removing skills, editing `config.toml`, managing credentials, and starting/aborting HTTP runs can only be performed by the operator via the Web UI or Operator terminal CLI.
- **The macOS app's secret stays in the server.** The server removes it from its own environment before starting anything, so no agent shell inherits it.
- **Browser sessions are explicit credentials, not cookies.** The web listener admits API requests only with a session credential, on top of its origin checks. Only a single-use, short-lived launch token from `rushdino open` starts a session; cross-site launch links are refused.
- **Replay protection is bounded and signature-first.** Only a verified signature consumes a nonce, and a full nonce cache refuses new signed requests instead of dropping live protection.

Why: keeping all agent backend operations in-process and gating every HTTP endpoint uniformly behind operator credentials avoids shell token exposure, header spoofing, and duplicate HTTP ACL checks.

## Code

| Path | Holds |
| --- | --- |
| `crates/security/src/shell_danger/` | The shell danger detector |
| `crates/agent/src/approval_review/` | Automatic review of a command |
| `crates/security/src/confinement.rs` | The Seatbelt policy for a confined process |
| `crates/agent/src/seatbelt/` | The macOS fence |
| `crates/agent/src/landlock_fence.rs` | The Linux fence |
| `crates/agent/src/tools/bash.rs` | The `bash` tool |
| `crates/agent/src/durable_shell.rs` | Shells that outlive a server replacement |
| `crates/agent/src/mission_folders.rs` | Build Session missions pinned to their project folder |
| `crates/server/src/api_routes.rs` | The Operator-only HTTP route table |
| `crates/server/src/request_auth.rs` | Request authentication (Operator HMAC & Browser Session) |
| `crates/security/src/auth_hmac.rs` | API request signing |
| `crates/security/src/browser_session.rs` | Browser sessions |
