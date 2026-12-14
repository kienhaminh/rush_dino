---
title: "Tools"
description: "The in-process tool set agents hold to work on files, coordination, memory, processes, and Spaces."
---

Agents execute RushDino backend operations directly through typed in-process tools rather than calling back into localhost HTTP endpoints through a shell CLI.

<Info>**Status:** Built.</Info>

## Rules

### In-process agent tools

- When a task has a step that no available tool covers, a bot with `bash` can write a script in its workspace, run it with an installed interpreter and verify its output. For example, it can download a video, check the file, and pass the workspace path to `channel_send` for upload.

- **No CLI-over-HTTP loop for agents.** Agents never receive caller tokens or server addresses in `bash` and never drive RushDino over localhost HTTP. All agent backend operations run inside the backend through typed in-process tools receiving explicit `ToolExecutionContext` via `ToolContext`.
- **Core domain and discovery tools** sit beside the core file, shell, web, skill, user, and messaging tools for Main and teammates:
  - `update_plan` tracks milestones when useful. Each update replaces the plan, with at most one step in progress. A short task can proceed without planning calls.
  - `web_search` accepts multiple queries in one call per turn. Use `web_fetch` to inspect individual results.
  - `team_tasks wait_for` records a [specific dependency](team.md#waiting-for-work) on the assignee's active card. Read it with `get` or disarm it with `cancel_wait`. The existing inbox delivers the continuation.
  - `group_chat` lets bots create, find and read [shared conversations](team.md#group-chats). Use `send_message` for an opening message, a reply with `parent_id`, or a targeted message with @mentions. In a group turn the final answer is the reply. A shared conversation needs no card. Use `create_task` to add a card without dispatching it. On a dispatched group card use `complete_task` to record its outcome. The runtime supplies the active task ID.
  - `team_tasks`: list, get, create, update, and delete/dispatch shared `/board` Kanban tasks (`bot_tasks`), and inspect bot roster entries (`list_agents`, `get_agent`). `created_by`, a task's origin channel, caller identity, and inbox dispatch provenance derive strictly from `ToolExecutionContext`. Dispatching a task its bot is still working on returns `already_dispatched` with the existing message instead of a second brief, and a blocked delivery leaves the task undispatched. When a bot finishes a task, its next backlog task is handed over on the same operator chat and root run.
  - `memory`: scoped search across Memory, Observations, eligible Guidance and pins, and the caller’s own lessons, self notes, self rules and task log (`search_memory`), conversation history (`search_history`, `read_history`, `get_history`), and the caller's durable inbox (`inbox`), plus bot self-management (`read_self`, `update_self_notes`, `update_self_rules`) scoped strictly to the caller's own bot ID (and unavailable in read-only background turns).
  - `routines`: list, inspect, create, update, and delete recurring scheduled routines (`agent_loops`) and inspect run history (`list_runs`). Peer bots may manage only their own routines (`actor_id`), Main may manage routines across the team, and read-only background turns cannot mutate routines.
  - `bash.process` can start, list, check status, read logs, wait on, and stop server-owned background processes under the exact same sensitive-file check, mission-folder workspace pinning, and process-group controls as `bash`.
  - `bash.widen` requests additional paths or hosts for a foreground server command. See [Safety](safety.md#runtime-guardrails) for review, grants and checkpoints.
  - `git_remote` pushes, fetches, pulls and clones repositories. `github` handles supported GitHub CLI actions through the server. Discover them with `tool_search`. Local Git operations stay in `bash`.
  - `generate_image`: generate one PNG under `documents/images` for general work using the configured local CLI or Gemini image backends.
  - `capabilities`: explain how to request client coding tasks in direct desktop chat.
  - `browser`: drive a real web browser in a tab of the bot's own ([Browser](#browser)).
  - `space` lists the desktop catalog, queues local file operations and records links as Results. See [Space](spaces.md).
  - `channel_send` posts text, buttons and media. In the current Telegram chat it also supports immediate text replies and edits, plus anonymous polls in groups and topics. [Channels](channels.md#speaking-out)
  - `channel_schedule` creates, lists and cancels one-off messages in the operator’s paired Telegram DM on direct request.
  - `channel_memory`: read or change the shared memory of the chat a channel turn serves (items and headline); its lead and members write, and only the operator's or staff's own messages make an instruction. Offered only in channel turns ([Channels](channels.md#chat-memory)).
  - `channel_react` lets a speaking bot place a native emoji reaction on the current group member’s message; `channel_delivery` chooses who speaks next and which message the final post replies to. Both are offered only in a channel turn with a live receipt ([Channel routing](channels.md#routing)).
  - `channel_history` lets a seated bot look up a public Telegram message by ID, search its text, or page through its current active group or topic. Offered only in channel turns ([Channel turns](channels.md#channel-turns)).
  - `channel_profile` lets each connected bot update its own Telegram name, bio, description or avatar silently. The tool accepts no target account. Outside channels, read-only sessions and provisional routine turns cannot use it.
  - `channel_roles` lets Main list channels, seats and people and change seat or platform-wide roles in a direct desktop conversation.
- **Unified 4-layer tool contract.** Every built-in and server-core tool implements `TypedTool` (with model-facing schemas compiled from `crates/catalog/tools/*.yaml` and checked against typed Rust arguments), registers once in `ToolRegistry`, says what it does and when to use it in its own description (a system prompt guide, `prompt_guide`, only for a rule the description cannot carry), says in which turns it is offered (`offered`, from the turn's `ToolExecutionContext`, so a tool that works only in a channel turn or only for Main with the operator stays out of every other turn's tool list and still checks its own authority when called), routes uniformly through `ToolRouter`, and executes via `ToolOrchestrator` with automatic output secret redaction.
- **Authority comes from context.** Actor identity, conversation, run, mission confinement, and read-only scope come exclusively from `ToolExecutionContext`, never from model arguments or shell env tokens.
- **Team administration.** In a direct desktop conversation, peers can discover `manage_bots` with `get`, `create`, `update` and `delete` for other teammates. Only Main controls reporting lines, model and inbox settings and resume. Telegram has no access to `manage_bots` or `channel_roles`, including in paired DMs. Both discovery and execution enforce the [caller rules](safety.md#operator-only-http). Use `agent_id` for one bot or `agent_ids` for a batch deletion, with exact IDs from `team_tasks list_agents`. See [roles and permissions](team.md#definitions-rules-and-sessions). Only the operator can install or remove skills, edit server configuration, manage credentials, start or abort HTTP runs and read runtime metrics, logs and traces.

Why: keeping core backend operations in a few compact tools, Spaces included in one `space` tool, keeps model context lean, avoids exposing operator-only parameters, and grounds every permission and attribution check directly in explicit execution context passed to `TypedTool::call` without subprocess/HTTP indirection.

### Harness

- **One workspace catalog.** Main and teammates share enabled built-in, server and connected MCP tools. The current chat and authenticated sender determine which definitions and actions the model sees on each turn. [External channels](safety.md#external-channels)
- **Runtime inventory.** `GET /api/agents/:id/runtime` lists registered tools and marks those available in a direct desktop chat with that bot as enabled. A tool can still restrict specific actions or require approval.
- **Workspace tool discovery.** Main and peers start a normal workspace turn with the available subset of `bash`, `read`, `memory` and `send_user`. When more tools are available, the harness also offers `tool_search`. Its query accepts up to 512 characters. A query of `*` lists the permitted deferred names without loading any schemas.
- **Selection.** Search accepts up to three exact tool names or a single known alias. A missing qualified MCP name alone yields no result. For a task description, the harness ranks permitted tools with BM25 over words and adjacent pairs. The shared [runtime instructions](context.md#live-deterministic-system-prompt) set the language for internal work, including discovery. Matching ignores case. Built-in tools have English summaries, aliases, examples and keywords. Exact tool identifiers stay intact. Other tools use their names and the first 1,024 characters of their descriptions. Discovery metadata stays out of the initial request.
- **When to load.** Exact names and unique aliases select tools directly. A task query loads only its top result when at least two indexed terms match and the score is at least 1.6 times the runner-up. This is a heuristic. A weak match returns up to three names and brief summaries for the bot to choose by exact name. No match returns a retry hint. Neither case adds a schema.
- **Schema lifetime.** Selected schemas appear once in the next request and remain loaded until that turn ends. The next turn starts from the current catalog. A search takes a tool round. The trace and compaction budget include only schemas sent on that model call. Successful `tool_search` spans record `discoveryOutcome` as `listed`, `loaded`, `candidates` or `miss`. The attribute contains no query text. Existing trace excerpts follow the usual redaction rules.
- **Execution.** Discovery changes what the model sees. The dispatcher still checks each call against the run's tools, permissions and limits, including calls using a name from history. Outside channels, card interactions, fixed review scopes and headless CLI bridges keep their own menus. If discovery is disabled or its name is taken, the harness sends the filtered menu directly.
- **The loop ends when the model returns no tool calls.** No `final_answer` or `finish` call is required. Text produced alongside tool calls stays internal; plain text is the reply only when no presentation tool succeeded in the turn.
- **The iteration limit bounds executed tool rounds:** `agent.max_iterations`, 100 when unset. After the last round the model may read its results and finish. A further tool request fails the run; no forced summary turns exhaustion into success, and a safety stop is not a successful answer. Messages already delivered stay visible. On operator chats with `agent.auto_recovery` enabled, the server follows up by waking Main in a separate bounded recovery turn rather than leaving only a raw error banner.
- **The harness budgets 32,000 output tokens for curated OpenAI and adaptive Claude models** and 8,192 for other models. Transports apply the cap where supported. The ChatGPT Codex Responses backend omits this parameter.
- **A response cut off by the output limit continues in the same run, a bounded number of times.** No tool in a cut-off batch executes; the model regenerates the calls, and a regenerated call identical to one already made is refused instead of risking a repeated effect or a resent message.

Why: keeping domain operations grouped into compact core tools keeps per-turn context lean while eliminating subprocess/HTTP indirection and bearer-token exposure inside `bash`.

### Domain functions

- **Every rule is a domain function:** validation, authorization by caller, cross-entity checks, transitions, receipts and SQL.
- **Tools, HTTP routes and the CLI are adapters.** An adapter parses its input, resolves the execution context or operator identity, calls one domain function and formats the result. It holds no rule. `repo_rules` refuses `sqlx::query` in route, CLI command and bot tool adapters.
- **One style for bot tools.** Parameter names and structured results are snake_case (older camelCase parameter names stay accepted as aliases); records the HTTP API serializes in camelCase pass through `snake_case_keys`. A closed set of values is an enum, a list is an array. A turn that may not act gets `AppError::Refused` with a stable code; bad input gets a validation error. A tool that would always refuse in a turn is not offered in it (`Tool::offered`).
- **An adapter never calls another adapter.** A route does not run a tool, and a server tool adapter calls domain modules directly inside the backend without going over localhost HTTP or importing from `routes::*`.
- **The caller is a domain input.** HTTP routes run unconditionally as the operator (authenticated by Operator HMAC signature); agent tools build the caller from `ToolExecutionContext` so every agent sees and acts only within its own scope. All Operator CLI commands parse through Clap and call Operator-authenticated REST endpoints directly, sharing one structured `ApiErrorEnvelope` (`error`, `code`, `retryable`) across middleware, auth, rate limits, and domain errors. `api_routes!` declares JSON request-body schemas verified against every CLI write route; the legacy dual-track `/api/commands/v1/invoke` command catalog RPC is retired.

Why: sharing domain functions across tools and operator HTTP/CLI adapters keeps validation and scoping uniform without routing agent tool calls back through HTTP.

### Local Space files

Bots create documents and other artifacts in My Space by default through desktop jobs. For user-supplied paths outside the folder, use `read`, `edit` or `write` with `target=client` to work on the original file. A name at the root creates an item directly in `~/.rushdino/space/`. For subfolders, supply the parent path. Check the returned `operation_id` before reporting success. A `write_file` replacement requires the revision returned by the read.

For `@local/` items the `space` tool accepts a relative path and a unique `operation_id` from an interactive turn in scope. Outside channels and background turns cannot request these jobs.

| Action | Device operation |
| --- | --- |
| `enqueue_local_check` | Check the shared identity, size and modification time. |
| `enqueue_local_read` | Read a UTF-8 text file up to 32 KiB. The `text:` result is untrusted file data. |
| `enqueue_local_render` | Render a saved local video project. Only the relative output path is returned. |

Use `local_job_status` or `cancel_local_job` with the same operation ID. Content jobs are scoped to the requesting chat and bot. If the computer is offline, leave the job queued and tell the operator. A changed input revision or revoked grant invalidates pending work. These actions grant no local shell access.

### Local CLI capabilities

- Relative server `read` looks in the workspace first, then the server home. Missing relative files report a lookup failure and suggest checking the directory. Traversal and protected-file checks still apply.
- `read` and `bash` default to `target=server`. The initial `bash` schema tells the bot to work on server files directly and never invoke coding CLIs on the server, even through scripts.
- Independently, the runtime rejects direct coding CLI commands (`codex`, `claude`, `agy`, `opencode`) before foreground, asynchronous or background launch, including the `background_process` tool. This check does not interpret arbitrary scripts.
- Only a direct desktop instruction to Main or a peer authorizes one matching `bash` operation with `target=client`. Start the message with `Dùng Codex CLI để …`, `Use Codex to …`, `Run Codex: …` or `codex exec …` to run the supplied task. Send `Check Codex CLI` or `Kiểm tra Codex CLI` for an installation check only. The run skips the `capabilities` check and any second confirmation. Codex receives plain text on stdin and runs in an empty temporary directory. Space file chats disable CLI requests. Never retry on another host.
- `read`, `edit`, `write`, `glob`, and `grep` with `target=client` operate directly on the connected desktop computer over the authenticated `/api/ws/client-fs` WebSocket bridge, for both Main and delegated teammates on operator turns (never from external channels). Paths must be absolute or start with `~/`. The desktop worker blocks sensitive credential files (`.env*` except `.env.example`/`.env.sample`/`.env.template`, `credentials.toml`, SSH keys), RushDino runtime private state, and operator credential stores. If no client FS bridge is connected, `read` with `target=client` in a direct desktop chat falls back to prompting the operator to pick a file (4,096-character limit).
- Client `glob` and `grep` require an explicit absolute or `~/` directory. Direct client reads of text files up to 1 MiB include a revision for the entire file even when returning a single page. The file picker supplies no revision. Pass the latest `expected_revision` on every client edit and overwrite. Without a revision, client write only creates a new file. Re-read after a change or conflict. Upgrade both desktop and server for checked mutations. Server file operations retain their existing read checks.
- The bot’s `capabilities` tool explains how to request Codex. The `bash` schema owns the execution procedure. Operator diagnostics at `GET /api/system/capabilities` still report server installations and provider transports. [Model connections](models.md) are configured separately.
- **Isolate conflicting edits.** The bundled `git-worktrees` skill explains how to separate concurrent writers and preserve local changes. It grants no permission to commit, publish, delete branches or rewrite shared instructions.

### Repository context

- **The first tool result in a git repository says what it is.** When a bot's tool call (`read`, `write`, `edit`, `glob`, `grep`, `bash`, `background_process`) first works in a git repository during a chat, the result ends with that repository's `git status --short --branch` (25 lines at most) and the `AGENTS.md` and `CLAUDE.md` files from its root down to the folder worked in. A deeper folder later adds only the files not yet shown. The note is per bot and per chat, so another bot or chat gets it again.
- **Bounded and guarded.** Each file is cut at 6 000 characters and the note at 12 000, with a pointer to read the rest. `git status` runs under the bot shell guard with a 5-second limit. A repository holding the runtime home or the user's home folder gets no note.
- **Git safety is in the prompt.** A bot with `bash` is told to follow those instructions, leave changes it did not make alone (no `git reset --hard`, `git clean`, `git checkout -- <path>` or `git stash` over them), never force-push a shared branch, and commit or push only when asked.

Why: a repository's own instructions say how to build, test and change it, and its status shows work in progress that a bot must not destroy. Adding them to the first result there, rather than to the system prompt, keeps the prompt cache intact and reaches chats where the repository only appears in a tool's path.

### Images

- **Inspect a render.** On [supported turns](models.md#provider-connections), `view_image` reads a server-side PNG, JPEG or WebP. `render_preview` takes a local HTML file and optional viewport width and height (240–2560 CSS pixels each, default 1440 × 950). Both respect workspace file boundaries. Search for these tools when you need to judge a composition or compare versions.
- **Static HTML previews run offline.** Python 3 with Playwright and a local Chrome or Chromium are required. A temporary sandboxed browser loads the document and eligible local styles, fonts and images beneath its directory. Scripts, network resources, hidden assets, links through symlinks and other documents are blocked. Each input is limited to 16 MiB and combined preview resources to 64 MiB. Use an authorized browser screenshot or a captured file for interactive states.
- **Model input is temporary.** Decoded images are limited to 24 megapixels and re-encoded to at most 1600 pixels per side and 2 MiB per image. The agent keeps up to four recent images within a turn for comparison, even across text-only tool calls. Images expire when displaced, compacted out or the turn finishes. Transcripts and traces retain text and metadata only. A model call's `toolImageCount` includes retained images. A screenshot path or a count alone cannot establish what the model understood.
- **`generate_image` (for agents) and `rushdino image generate` (for the operator CLI)** share `ImageGenerator`, return one result after saving the PNG. Space file missions disable server image generation. The operator CLI and general chats use the runtime home's `documents/images`.
- **Backends are local CLIs first.** Without a named backend it tries each in a fixed order, moving on only when one is unavailable or denies authentication or quota. A named backend never switches.
- **Recover from input errors.** Correct rejected inputs before retrying. Avoid duplicate generations when the outcome is uncertain and respect the requested backend.
- **The `[local_clis]` config section says where those CLIs are;** a `[coding_agents]` section is read as the same thing.

Why: one shared `ImageGenerator` keeps backend fallback and billing attribution uniform for both in-process agent calls and operator CLI runs.

### Browser

- **One tab per bot, in the operator's own Chrome by default (headless on Linux).** The `browser` tool drives [agent-browser](https://github.com/vercel-labs/agent-browser): the server keeps one agent-browser session per bot, pinned to a tab it opens for that bot, so no second browser starts and a bot never takes a tab the operator has open. Chrome 144 or newer needs remote debugging turned on once at `chrome://inspect/#remote-debugging`, and Chrome asks the operator to Allow each connection. `[browser] mode = "headless"` instead shares one headless browser between bots, for a server with no desktop Chrome, and is the default on Linux; `[browser] cdp` names a DevTools endpoint to attach to.
- **Bots ask before they first visit a site, and before they act on it.** The operator's Chrome is signed in as them, so before a bot opens a page on a site, or reads (snapshot, text, screenshot) a page whose site nobody allowed, the operator is asked in the chat its work came from, naming the bot, the site and the address. "Allow on <site>" lets that bot open, read and act there until its tab closes; "Allow this once" lets it look at that one visit, and asks again before it clicks. Before a bot clicks, types, presses a key or chooses an option on a site it was allowed only to visit, it asks again; "Allow this once" there covers one step. Scrolling and waiting need no approval. A turn with no chat to ask in cannot open a site or act. Background sessions and turns from an outside channel cannot use the browser at all.
- **Only the commands the tool sends run.** agent-browser runs with this install's own namespace and config and a deny-by-default action policy that allows navigation, reading, screenshots and form input; scripts, cookies and storage, uploads, downloads, network routing and the operator's tab list are refused. Pages open only over http and https.
- **Tabs close by themselves.** A bot's tab closes after `[browser] idle_minutes` (default 10) unused, when the bot closes it, and when the server stops; tabs a previous run left open close at startup. Each agent-browser daemon also exits a few minutes after its last command.
- **Screenshots are files.** A screenshot is saved under the turn's workspace (`screenshots/`) or the runtime home's `documents/screenshots`. The bot decides whether to show it. On a supported turn, the screenshot also goes to the model as visual input when possible. Check the tool's attachment status for failures.
- **Installed on first use.** The server downloads the pinned agent-browser build for its platform from the npm registry, checks it against the integrity hash in the code, and keeps it under the runtime home; `[browser] binary` names another copy. `[browser] enabled = false` removes the tool.

Why: a bot that can only fetch pages cannot work on sites behind the operator's sign-in. Attaching to the operator's running Chrome costs only a tab instead of a second browser's memory. That same Chrome holds the operator's sessions, so even opening a site is the operator's call, asked where they already are: a page the bot opens is signed in, and its address alone could carry data out.

### MCP servers

- **Any MCP revision at one URL.** An `[[mcp_servers]]` entry names a URL and an optional `auth_header`. RushDino first speaks the stateless 2026-07-28 protocol (`server/discover`, `_meta` and the `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name` and `Mcp-Param-*` headers on every request). A 400, 404 or 405 without a 2026-07-28 error, or a refused `server/discover`, makes it open a 2025-03-26 to 2025-11-25 session (`initialize`, `Mcp-Session-Id`), and a 400, 404 or 405 to that makes it use the deprecated HTTP+SSE stream (2024-11-05). The transport that answered is tried first on the next reconnect. `/api/mcp/status` reports each server's `protocol_version`.
- **Tools stay current.** Every page of `tools/list` is read. A server that announces tool changes is followed on `subscriptions/listen` (2026-07-28), the session's GET stream or the HTTP+SSE stream; one that does not is listed again every half hour, or after its `ttlMs` when that is longer (at most six hours). A tool whose `x-mcp-header` annotation breaks the spec is left out.
- **A server's question goes to the operator.** RushDino declares form elicitation on 2026-07-28 requests. A `tools/call` that answers `input_required` (such as Gmail asking before a send, a trash or a share) shows each form question as a card in the chat the turn's work came from (a teammate asks in the operator's chat): one choice becomes a question with the server's own choices, other forms a form with typed fields. The answer goes back on a retry with the same arguments, the server's `requestState` echoed as is; a server may ask up to three times per call. Every question is asked; no answer is kept for a later call. A dismissed card, an answer typed instead of a choice, or a deny choice tells the bot the operator said no and not to try another way. When the paired operator requests an action in a Telegram group, these questions go to the private desktop chat. A background session or an unverified sender cannot answer a connector question. Other requests (sampling, roots, URL elicitation) are not declared, and are refused if a server sends them anyway.
- **Connectors are added in the app.** Settings › Connectors lists the ready-made ones as compact rows: Gmail (full access or read only), Google Drive, GitHub (full access or read only, GitHub's read-only tools), Railway, Vercel and Supabase (full access or read only, which also runs its SQL read only). Any other MCP server is added by name and URL on Settings › MCP servers, with no sign-in, a browser (OAuth) sign-in, or an API key sent as a Bearer `Authorization` header; there its address and key can be changed later. A connector counts as ready-made when its address is a ready-made one's. The status lists whether a server sends a fixed header (`header`), never its value. Adding, changing and removing write `[[mcp_servers]]` in `config.toml`. Changing the URL, scopes or sign-in kind reconnects the server.
- **Signing in is OAuth, done once.** A connector with `oauth = true` finds its authorization server from the MCP server (protected resource metadata, then the server's OAuth or OpenID metadata, which must offer PKCE with S256). It uses the OAuth client saved for that issuer, else RushDino's client ID metadata document when the issuer takes one (CIMD: `https://kienhaminh.github.io/rush_dino/oauth/client.json`, published from `deploy/pages/`; Vercel and Railway), else registers one when the issuer allows it (Supabase); Google allows none of these, so the operator pastes the desktop client (its JSON file or ID) made from the Google Cloud link the app opens, saved once for every Google connector. GitHub allows none either, so the operator registers a GitHub OAuth app from the link the app opens, with the callback URL `http://127.0.0.1/callback` (GitHub lets a loopback redirect use any port), and pastes its client ID and secret, one per line; the secret goes to GitHub in the token request form, and a refusal GitHub sends with HTTP 200 still reads as a refusal. The browser comes back to a one-time `127.0.0.1` address on the operator's computer, and the desktop passes the answer to the server, so signing in works the same with a remote server. Asking for `offline_access` also asks the operator to consent, so OpenID servers such as Railway hand out a refresh token. RushDino sends the MCP server as the `resource`, checks `state` and the issuer the answer names, and keeps the tokens in `credentials.toml` (masked by the credentials API, never written through it, and blanked out of tool output). It renews the access token before it expires and once when the server refuses it; when the refresh token stops working, the connector shows **Sign in required** and its tools say so. Signing out or removing a connector revokes its tokens.
- **Connected accounts belong to the workspace.** Connecting an app makes its tools available to current and future bots. Older connector settings with a bot list load into the same shared catalog. Read-only operations use the authority of the current request. For other operations, a tool-free reviewer compares the proposed call with the original operator request. A clear mismatch stops the call. If intent is uncertain or the reviewer is unavailable, the operator can approve that exact call once in the private desktop chat. A changed connection, changed tool definition or cancelled run invalidates an outstanding approval. See [Safety](safety.md#external-channels).

The workspace shares an authenticated connection. Each call still uses the access granted by the service and observes any confirmation the service itself requires.

### File tools

Main and peers start with `read` and `bash` for computer work. They can load `write`, `edit`, `glob`, `grep` and `background_process` through `tool_search` in the workspace. These five tools are unavailable in external chats and Telegram card turns. Disabling `bash` also disables `background_process`. The guarantees below about exact edits and file digests apply to the specialized file tools. Inspect current contents before editing and verify the diff afterwards.

- **Nothing is cut silently.** `read` returns numbered lines and, for a long file, where to continue. Binary and non-UTF-8 files are refused.
- **Edits are exact and atomic.** Each edit must match exactly once unless it asks to replace all; a call's edits apply in order and write once, all or nothing. A failure names the edit and why. The result is a diff.
- **Stale writes are refused.** An `edit`, or a `write` over an existing file, is refused when the session has not read the file or the file has changed since the session last read or wrote it. A new file needs no read. Delegates sharing a conversation keep separate records, and read digests persist across server restarts in SQLite while writes always verify live disk bytes.
- **Kept as found.** Single-style line endings stay intact, mixed-line-ending files keep original line endings on untouched lines rather than normalizing the whole file, and a byte-order mark, the final newline, and permissions are preserved. `write` never replaces a binary file.
- **Credentials files cannot be read,** and their diffs and near-match hints are withheld.

Why: a coding agent spends turns retrying edits that miss on whitespace or match twice; naming the failing edit fixes most misses in one retry, and the diff confirms the change without a re-read. Writing over a file the agent has not seen, or has seen an older version of, silently loses changes made by the operator, a delegate or the agent's own shell. Accepted cost: an agent must read a file before changing it.

### Long output

- **Clipped output keeps its start, its end and the failing lines.** When a command's output exceeds the bound, lines that report a failure and the lines after them survive from the cut middle, and every gap says how many lines it dropped.

Why: cut at the bound alone, a long build or test log loses the failure in its middle; keeping the failing lines keeps the signal without raising the bound.

### Background processes

Use `bash` with a command and `process: {"action":"start"}`, or set `async_after_ms` to start once and wait briefly for completion before returning a handle. Follow up with a `process` action of `list`, `status`, `logs`, `wait` or `stop`. These operations require the background process facility in the turn's scope.

- **The server owns them.** The `process` field on `bash` (and `rushdino process` for the operator CLI) starts, lists, reads, waits on and stops processes that outlive the turn or `bash` call that started them.
- **Same runtime guardrails as `bash`.** An agent's start runs under the same sensitive-file command check, OS shell guard (Seatbelt on macOS, Landlock on Linux; [Safety](safety.md#runtime-guardrails)), mission-folder workspace pinning, and process-group controls as `bash` (with no approval prompt, and never without the guard). Owner, workspace, and confinement come from `ToolExecutionContext`, never from model arguments. The operator's own starts run without mission confinement.
- **Stopped with their owner, timeout, or restart.** A process stops when its lifetime ends, when an optional output idle timeout expires (`idleTimeoutSecs` / `rushdino process start --idle-timeout`), when its owning delegation turn finishes (`delegation_ended`) or conversation/run resets, and when the server stops. Each process emits a `process` trace span under its caller turn and persists bounded private (`0600`) `.log` output cleaned up on pruning and restart; running process records write atomically to `running.json`, and a restarting server verifies live process-group membership and marker environment before reaping leftovers.
- **Visibility.** An agent sees and controls the processes it started; the operator sees all.
- **`bash` refuses to background.** Any unquoted backgrounding `&` (including mid-command or multiline) or detaching command (`nohup`, `disown`, `setsid`) is refused before running with a message naming the process option, and shell timeouts remind the caller to use it. The check skips literal data in a simple leading single-quoted here-document such as `cat >> tests.rs <<'RS'` and still checks commands after the closing delimiter.
- **Output and count are bounded.**

Why: a coding agent that cannot keep a dev server or watcher running cannot try what it built, and backgrounding inside `bash` either dies with the call or escapes every stop and record. Reusing `bash`'s guardrails keeps one rule for what an agent may run and where it may write without routing back through localhost HTTP.

## Checking tool discovery

Run `cargo test -p rushdino-agent --lib tool_search::eval -- --nocapture` with a disposable `RUSHDINO_HOME`. The test builds each catalog from the distinct tool names in its fixture. It checks exact names and aliases separately, reports the first and top-three matches for English task descriptions, and flags wrong automatic loads. A candidate can rank first without being loaded.

Use `cases.tsv` for development. Report `validation.tsv` separately to show how well ranking transfers to other phrasings. Both tests require at least 95% first matches and 99% top-three matches. Collect fresh queries when the validation set informs a ranking change. These tests measure local retrieval. They do not measure whether a model chooses to search, selects the right candidate, or completes the task.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/tool_search.rs`, `crates/agent/src/tool_search/` | Per-turn discovery, English metadata, BM25 ranking and offline evaluation |
| `crates/agent/src/tool_contract.rs`, `crates/agent/src/tool_registry.rs`, `crates/agent/src/tool_router.rs`, `crates/agent/src/tool_orchestrator.rs` | 4-layer typed tool contract, `schemars` schema generation, active tool routing, and redacted execution |
| `crates/server/src/broker/` | Server-side execution brokers (shell commands, user input, image generation) |
| `crates/common/src/error.rs` | Shared `AppError` taxonomy (`code`, `retryable`) and `ApiErrorEnvelope` |
| `crates/agent/src/tools` | Core built-in tools (`crates/agent/src/tools/{team_tasks,manage_bots,memory,background_process,generate_image}.rs`, file, shell, web, skill, user, and messaging tools) |
| `crates/server/src/agent_tools/` | Server-owned in-process tool adapters (`capabilities`, `channel_send`, `channel_memory`, `channel_history`, `channel_react`, `channel_profile`, `channel_roles`, `space`) |
| `crates/server/src/capabilities_service.rs` | Shared capabilities domain report for `GET /api/system/capabilities` and the `capabilities` tool |
| `crates/server/src/agent_tools/spaces.rs` | The `space` tool |
| `crates/server/src/agent_tools/browser.rs`, `crates/server/src/browser/` | The `browser` tool, bot browser sessions, approvals, and the pinned agent-browser install |
| `crates/server/src/api_routes.rs` | Authoritative REST route table (`ROUTES`) and `[body T]` request schemas |
| `crates/cli/src/commands` | Unified Clap Operator CLI commands calling REST endpoints |
| `crates/cli/src/api_client.rs` | Operator HMAC REST client with per-request timeouts and `ApiErrorEnvelope` parsing |
| `crates/cli/src/commands/inspect.rs` | `rushdino inspect` (`--list`, `<alias>`, or `/api/...`) read-only endpoint inspection |
| `crates/agent/src/file_edit_ops/` | Exact edits and diffs |
| `crates/agent/src/file_search.rs` | Where `glob` and `grep` search, the folders they skip, and matching |
| `crates/agent/src/shell_runner.rs`, `crates/agent/src/shell_guard_lift.rs` | Running a bot's shell command, the credential-file check, and asking the operator to run one command without the shell guard |
| `crates/agent/src/user_input.rs` | A bot's question or form for the operator, its checks, and the request bound to the turn's chat |
| `crates/agent/src/bot_messages.rs`, `crates/agent/src/bot_self.rs` | `send_user` messages; a bot's own rules and seat notes |
| `crates/agent/src/web_search_client.rs`, `crates/agent/src/web_page.rs` | Web search requests; fetching and reducing one page |
| `crates/agent/src/tools/group_chat.rs` | `group_chat` lists, creates and manages [group chats](team.md#group-chats), reads messages and linked work, sends messages and creates board tasks |
| `crates/agent/src/board_work/`, `crates/agent/src/agent_loops/bot_access.rs`, `crates/agent/src/tools/group_chat.rs`, `crates/server/src/spaces/bot_access.rs`, `crates/agent/src/team_ops/bot_admin.rs` | What a bot's turn may do with board tasks, routines, group chats, Spaces and bot definitions |
| `crates/agent/src/file_state.rs` | What a session has read |
| `crates/agent/src/command_output.rs` | Clipping of long output |
| `crates/agent/src/background_processes/` | Background processes |
| `crates/agent/src/images.rs` | Image generation |
| `crates/server/src/local_cli.rs` | Coding agent CLI binary probe (`codex`, `claude`, `agy`, `opencode`) |
| `crates/server/src/routes/system.rs` | `GET /api/system/capabilities` and system inspection HTTP adapters |
| `crates/server/src/mcp_manager/` | Operator MCP servers: era detection, Streamable HTTP and HTTP+SSE clients, OAuth sign-in and token renewal, tool discovery and calls, a server's questions put to the operator |
| `crates/server/src/mcp_connectors.rs`, `crates/server/src/routes/connectors.rs` | Adding, changing and removing connectors, presets, OAuth clients, sign-in and sign-out |
| `crates/cli/src/commands/capabilities.rs` | `rushdino capabilities [--json]` command |
