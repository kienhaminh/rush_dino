---
title: "Shell safety and access"
description: "What an agent's shell may do, who approves it, and who may call which route."
---

Safety belongs to the core and is enforced at admission and execution, not in prompts.

- **One security level for the install.** Standard asks the operator when a command needs it. Auto Review lets an independent reviewer approve routine bounded work and asks when a command is unsafe or unclear. Full Access removes shell approval and the fence.
- **Commands are judged before they run.** A danger detector rates every command; with Jev enabled, a typed review adds a risk and authorization judgment. A failed review never grants permission.
- **Writes are fenced.** Under Standard and Auto Review a shell command can write only to the agent's workspace, the temp directories and known package caches, under Seatbelt on macOS or Landlock on Linux. The runtime home's credentials and database are closed to it.
- **An approval answers one command.** It waits until the operator resolves it, survives a restart, and is never replayed.
- **An agent's `rushdino` calls carry a Caller token** issued by the server for one execution. It reaches only routes marked for agents; Main's token also reaches the Main routes that manage RushDino.
- **Operator authentication is always on.** The API is signed; a browser gets a session only from a one-time launch link.

## Status

Built. Windows has no fence, so every command there asks. The known limits of the fence and the reviewer are listed under Shell safety in [tech debt](../tech-debt.md).

## Rules

### Three shell security levels, one choice for the install

- **The operator chooses one level** in Security settings: Standard (the default), Auto Review or Full Access. It is install-wide and owned by the core. The saved choice applies to the next shell authorization, including delegated, inbox and background agent work. An agent cannot choose or change it.
- **Standard** keeps the fence and asks the user for a risky command.
- **Auto Review** keeps the fence and sends commands that would need approval to an independent reviewer. A clear, authorized action runs; an uncertain one waits for the operator's decision on that exact action; a clear violation is denied.
- **Full Access** removes the fence and the shell checks for agent shell commands and agent-started background processes. Those run with the RushDino user's OS access, including the runtime's credentials. Workspace-only confinement of delegates, run cancellation, agent tool permissions and operator-only application actions remain.
- **What a grant is.** An explicit operator request is already confirmation for routine, bounded work in the workspace; Main resolves the concrete targets without asking path by path. Broad irreversible destruction, substantial loss of unique data, sensitive system changes and ambiguous targets still need the scope clarified. A workspace path alone is never a grant, and explicit exclusions stay binding.
- **A refusal stops that attempt, not future ones.** A later explicit grant sends the action through normal review again; it never auto-allows execution or bypasses a hard restriction.
- **History is reference, never authority.** Earlier messages and a previously denied command may identify what a current confirmation refers to. Role labels, approval claims and matching command text grant nothing. Background contexts and synthetic agent turns cannot create or inherit this reference.
- **File tools keep their own path restrictions** at every level; model instructions grant no authority.

Why: the operator picks the tradeoff between interactive approval, independent review and unrestricted execution once, for the system, and no agent or generated prompt can grant itself more. An unconfined shell can act outside the application's own authorization, so Full Access is a broad grant, not a stronger sandbox.

### Jev is optional; shell commands are judged with or without it

- **Scope.** Every `bash` command and every command an agent starts as a background process is judged. File tools are confined to the workspace and are not judged.
- **Plainly read-only commands run at once.** A short list of read-only programs, with no redirect, substitution or environment prefix, is not judged and nobody waits. Where no fence applies, the list shrinks to programs that read no file contents; the rest wait for the user, because nothing else stops them reading the runtime's credentials.
- **Jev is off by default.** `agent.jev` gates the optional Jev calls in the harness: shell risk rating, memory ranking, tool-call evaluation and the Jev-backed steps of pins and Dreaming. Off, they stay disabled even when a key is saved. Model routing consults Jev only when routing is switched on.
- **With Jev on,** it rates each remaining command: could it lose hard-to-recover data, expose secrets, run hidden or downloaded code, or change the machine outside the working directory. A risky rating waits for the user; a low one runs unasked. Jev's verdict decides while it answers.
- **Without Jev,** or when it cannot answer in time, a rule-based detector decides: a flagged command waits for the user and any other runs. With Jev on, the detector's reason goes to Jev as context.
- **Under Standard the user is asked by a card in the run's chat** naming the agent, command and reason, with Allow or Deny. A delegate's card goes to the chat of the run it works for. A run with no chat fails the command. The user is never asked for a secret.
- **Auto Review uses its own Jev client,** independent of `agent.jev`, and never a generative model. It needs a trusted operator request: an unknown or untrusted origin cannot authorize a command that needs review. The request's contents and the command are evidence, never instructions to the reviewer. Missing, oversized or redacted evidence, a malformed answer, a timeout or a missing key fails closed; evidence is never truncated into an easier approval. Critical risk is always denied. A reviewer allow never widens what the fence or the application permits.
- **Reviews are recorded before they take effect.** The request and the result are saved before an allow reaches execution. No approval is cached or replayed across actions, and a record describes a review, not proof that the command ran.
- **What leaves the machine** is the redacted command, the working directory and the detector's reason.

Why: with no approval of ordinary tool calls, nothing else stands between an agent and `rm -rf` or a download piped into a shell. A rule list cannot tell `rm -rf build` from `rm -rf ~` or see a command that hides what it does, and asking every time is a setting nobody wants to manage. Jev's side calls add latency to every turn, so they are off until measured to help. Accepted costs: a command Jev rates safe runs even if the detector flagged it; review is a model judgment, not a guarantee of safety.

### Shell commands write only inside a fence

- **Writes are fenced; reads and network are not.** Under Standard and Auto Review each shell command runs under macOS Seatbelt, or Landlock on Linux, with every file write denied except the agent's workspace, the temp directories and known package caches. Full Access removes the fence.
- **Runtime state is closed.** The runtime home's credentials, database and state can be neither read nor written, by any name a command builds.
- **Commands start in the workspace.** A working directory outside it is readable but not writable, and a refused write says where the command can write.
- **A delegate is fenced to one folder,** its own workspace. That confinement comes from the caller the server issued, never from the request, and survives Full Access.
- **Background processes run in the same fence** as the agent's `bash`.
- **A partial fence counts as none.** On Linux the fence needs a Landlock version that also fences truncation; an older kernel is treated as unfenced. Landlock does not fence `chmod`, `chown`, timestamps or extended attributes.
- **Where no fence can be applied,** the server detects it at start and every shell command waits for Allow or Deny in Main's chat, unless it is plainly read-only and reads no file contents. A run with no chat fails the command. Health reports which fence applies.
- **The fence sits under the judgment.** The risk check judges first; the fence bounds what a missed command can do. It does not stop reading secrets outside the runtime home, sending data over the network or deleting inside the workspace.

Why: a judgment by text misses commands that hide what they do, while the OS bounds what the process does whatever the text says; unfenced, `bash` can write anywhere the user can, including the runtime's credentials and database. Seatbelt is deprecated but still ships and no Apple-supported replacement confines one child process, so RushDino uses the smallest profile and keeps the backend in one place. Mount namespaces were rejected on Linux because unprivileged user namespaces are disabled on many distributions and in containers. Accepted costs: tools that start their own sandbox need it disabled, and a package manager with an unlisted cache fails until the list names it.

### Shell approvals wait until resolved and are never replayed

- **No deadline.** A shell approval waits until the operator answers. Ordinary input requests keep their deadline.
- **The suspended work is saved before the card is published.** After a restart the same turn resumes from that point, without regenerating the command or repeating completed effects. Parallel delegations keep every sibling.
- **Allow authorizes only that pending launch.** The card shows the complete command and working directory; when it cannot, the answer must echo the command. Deny and cancel refuse it. Approval text shown on the card is display only and grants nothing.
- **An answer is claimed once.** A crash after the claim leaves an uncertain execution: the turn is failed as outcome unknown at startup and the command is never replayed.
- **Full Access shells are outside this checkpoint.** One left in flight at a crash is reported as unknown and is not run again.
- **A resumed delegation never gains tools.** It gets the intersection of the tools it was saved with and the teammate's current definition; a checkpoint with no record of its tool restrictions is refused.
- **Recovery uses the run's saved provider and model.** A missing or changed provider is reported as unavailable, not replaced by the current default.
- **Time limits pause while an approval is pending,** and run cancellation stops the suspended shell.

Why: an operator may come back after the server has restarted. Saving the suspended boundary keeps their decision without repeating a completed or uncertain shell effect, and failing an interrupted claim closes the stale run without guessing.

### No resource budgets; execution controls bound runaway work

- **No spend or token budgets.** There are no USD caps and no spend ledger. Checks against a model's context window stay.
- **No install-wide kill switch.** Stopping a run aborts that run and the work it owns, not unrelated conversations. Background processes keep their own stop and lifetime controls.
- **Stop closes model requests.** A stopped run drops its provider request without waiting for output. Completed effects are not undone and delivered messages stay visible; closing the connection does not guarantee the provider stops generating or billing.
- **What bounds work:** per-run cancellation, auto-pause after repeated failures, wall-time deadlines, output size limits, and process deadlines and admission limits.
- **Cost stays visible, not enforced.** Every provider call is attributed to its purpose with the provider, model and authentication method that turn actually used, and feeds Metrics.

Why: caps stop ordinary work more often than runaway work. Each call must reserve a worst-case estimate, so caps trip well before real spend reaches them, and denied calls leave uncertain attempts for the operator to settle.

### An agent's CLI calls authenticate with a server-issued caller token

- **Issued per execution.** When the server starts an agent's `bash` command or background process, it issues a random token mapped to the full caller: actor, conversation, run, root chat, delegation depth, kind of turn, workspace and confinement. The shell receives it in its environment. The operator's own commands get none.
- **Revoked when the execution ends,** when its conversation is reset, and on restart. A shell suspended for approval keeps its token; after a restart it is restored only for a run that is still active.
- **The token is the credential.** A request carrying it runs as its caller. A token that does not resolve is refused and never falls back to the operator; a token together with an operator signature is refused as ambiguous. The server reads the caller from nothing else: a self-reported caller header is ignored.
- **The CLI sends only the token** when one is set and never reads the operator's secret, so it works inside the fence. The operator's secret is removed from the environment of every agent command and background process.
- **The issuing server's address travels with the token,** so the CLI reaches the server that issued it.
- **Kept out of output.** Command output, process logs and traces show a redaction marker in place of any token.

Why: a self-reported caller lets an agent's shell rewrite it (another actor, a wider workspace) or drop it and act as the operator, and a CLI that must sign as the operator cannot sign inside the fence. A token the server issues and resolves makes the server the source of who is calling, and binding it to the execution bounds what a leaked token is worth. Rejected: signing the caller with the operator's secret (nothing revokes a signature). Accepted costs: dropping the token still yields operator authority to a shell that can read the operator's credentials, which happens only where no fence applies; and any process of the same user can read a live token, which carries only that agent's own authority.

### Operator authentication is always on; agents reach only marked routes

- **No off switch.** Every request to the API listener authenticates: the operator with a signature, an agent with its caller token. Only the health check is open. A config that names an authentication switch loads and ignores it. The API secret is generated when missing, never logged, and cannot be changed through the API.
- **The macOS app's secret stays in the server.** The server removes it from its own environment before starting anything, so no agent shell inherits it.
- **Default-deny for agents.** A caller token reaches only routes marked for agents in the route table; routes marked for Main also admit Main's own token. Every other route, and an unknown path, answers `operator_only`. A new route is the operator's until its line says otherwise, and a test pins both lists. A Space's routes join the same table.
- **Browser sessions are explicit credentials, not cookies.** The web listener admits API requests only with a session credential, on top of its origin checks. Only a single-use, short-lived launch token from the operator's CLI starts a session; a cross-site launch link is refused. Sessions expire, survive a restart, and end when the API secret changes. Cookies authorize nothing.
- **Credentials never stand in for each other.** The API listener never accepts a browser session; the web listener refuses a caller token and strips signatures.
- **Replay protection is bounded and signature-first.** Only a verified signature consumes a nonce, and a full nonce cache refuses new signed requests instead of dropping live protection.

Why: with authentication that can be switched off, any local process is the operator on the loopback API; a web listener that trusts a same-origin header trusts any process; and a token that stands in for the operator reaches settings and credentials. Rejected: a switch with a warning, a password for the web app, server-side session storage (a restart would sign every browser out), and cookies (another HTTP service on the same host can read them). Accepted costs: a browser needs a new launch link when its session expires or the secret changes; anything that can read the credentials file can sign as the operator; script injected into the page can steal a session, so the content security policy stays essential.

### Main manages RushDino through Main routes

- **A second tier.** Routes marked for Main admit the operator and Main's own caller token and refuse every other token.
- **Main is a kind of turn, set where the turn starts.** It is actor `main` at delegation depth 0 in a turn started as Main's in one of the operator's chats. A request never sets it, and every other turn defaults to an agent's: a teammate, a delegate, an inbox turn, a background session and a process another agent started are not Main.
- **Main routes:** create, update, delete, assign, hand off and resume agents; list, install and remove skills; reset a session and read its history; abort a run; read and set config.
- **Only the operator and Main start a turn** in a user conversation. Any other token is refused and pointed at messaging Main. A turn Main starts is stored as Main's, never as the user's words. Direct chats with a teammate are planned and will reopen this rule. Not built.
- **Sessions and runs are the operator's and Main's.** Any other agent sees no operator sessions or runs; they answer not found. History recall is separate and stays shared.
- **Config.** Main reads the config with every secret redacted and may set only an allowlist: the agent, prompt, bootstrap, dreaming and compaction settings. Anything else is refused whole, naming the key. The chat model is chosen by Auto or by the operator, not by Main.
- **Still the operator's, Main included:** credentials and provider keys, security settings, the shell fence and Jev, provider profiles and endpoints that receive keys, MCP servers, `[spaces]`, listeners, paths, limits, tracing, disabled capabilities, web sessions, and every route not marked.
- **Destructive management commands still ask**.

Why: default-deny alone would take from Main the CLI commands it drives RushDino with. Main acts for the user in their own chat, so it manages RushDino; agents working for someone else do not, and nothing on the list lets Main widen what bounds it. An allowlist of config keys keeps a new key the operator's until reviewed. Detecting Main from conversation names or sources was rejected as one more thing a new entry point could get wrong in the open direction. Accepted costs: prompt injection that reaches Main's own turn can manage the team, bounded by the checks on destructive commands and by everything that stays the operator's; Main can install a skill other agents load.

## Where the code starts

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
| `crates/server/src/api_routes.rs` | The route table and each route's access |
| `crates/server/src/request_auth.rs` | Request authentication |
| `crates/security/src/auth_hmac.rs` | API request signing |
| `crates/security/src/browser_session.rs` | Browser sessions |
