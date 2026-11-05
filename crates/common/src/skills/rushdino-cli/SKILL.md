---
name: rushdino-cli
description: Use the rushdino CLI to manage RushDino system operations. Covers session management, images, sending messages to agents, recovering workflows, and managing projects, skills, config and runs. Use when you need to interact with the RushDino system programmatically rather than through tool calls.
metadata:
  category: system
  tags: rushdino, cli, sessions, images, workflows, projects, skills, config, runs
---

# rushdino CLI Reference

Use the `bash` tool to invoke these commands. Add `--json` for machine-readable output — always use `--json` in automated or agentic contexts.

If the server is not running, commands exit non-zero with a clear error on stderr.

From an agent's shell the CLI runs as that agent. Rows marked **Main** run only from Main's own shell (in its own chat, not delegated; Main in a Project acts only on that Project); a teammate, delegate, Project agent, Workflow session, scheduled turn or background session gets 403 `operator_only` from them, so ask Main or the user. A background session (a UI action) only reads: a command that changes anything gets 403 `read_only`. Credentials and provider keys, `security.*` and the other settings that bound agents, approving drafts, Specs and Workflows, Environment handoff and releasing the kill switch are the operator's alone: everyone gets `operator_only`, so ask the user to do them in the app.

---

## Sessions

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino session list [--project <id> \| --global] [--json]` | List sessions; each has `layer` (`project` with `projectName`, or `global`). General sessions are the user's and Main's: Main in a Project sees that Project's and general ones, any other agent only its own Project's (none outside a Project; recall past talk with `session search`) | `rushdino session list --project p1 --json` |
| `rushdino session get <id> [--json]` | Get session details, with its layer and Project | `rushdino session get abc123 --json` |
| `rushdino session history <id> [--limit N] [--json]` | **Main.** A session's latest runs | `rushdino session history abc123 --json` |
| `rushdino run start --conversation <id> --message <text> [--json]` | **Main.** Start a turn in a session; without `--conversation` it runs in Main's desktop chat. Other agents get 403 `turn_forbidden`: use `rushdino agent message main` | `rushdino run start --conversation abc123 --message "Summarize" --json` |

Sessions are not created, archived or deleted from the CLI.

---

## Images

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino image generate --prompt <text> --name <snake_case> [--codex\|--antigravity\|--gemini] [--resolution 1K\|2K\|4K] [--aspect-ratio <w:h>] [--json]` | Generate one PNG under `documents/images`; returns `path` and `provider`. Without a backend flag: Codex, then Antigravity, then Gemini | `rushdino image generate --prompt "orange dinosaur logo" --name dino_logo --json` |

It waits minutes: give the `bash` call a `timeoutSeconds` of 200.

---

## Agents

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino agent list [--json]` | List all available agents | `rushdino agent list --json` |
| `rushdino agent get <id> [--json]` | Get details for a specific agent | `rushdino agent get agent-id --json` |
| `rushdino agent message <to> --message <text>` | Message a teammate's inbox as the agent running the command (Main from a terminal) | `rushdino agent message stego --message "Sources for the price page?"` |
| `rushdino agent inbox [--json]` | Read and mark the calling agent's unread messages | `rushdino agent inbox --json` |
| `rushdino agent delete <id> [--json]` | **Main.** Delete a teammate's definition | `rushdino agent delete scout --json` |

---

## Workflow recovery

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino workflow list [--json]` | List Workflow definitions | `rushdino workflow list --json` |
| `rushdino workflow get <id> [--json]` | Inspect a Workflow definition | `rushdino workflow get workflow-id --json` |
| `rushdino workflow delete <id> [--json]` | **Main.** Hide an unused Workflow definition; revisions remain in history | `rushdino workflow delete workflow-id --json` |
| `rushdino workflow run list [--json]` | List Workflow runs | `rushdino workflow run list --json` |
| `rushdino workflow run get <id> [--json]` | Inspect a Workflow run and its attempts | `rushdino workflow run get run-id --json` |
| `rushdino workflow run pause <id> [--json]` | Pause a running Workflow run | `rushdino workflow run pause run-id --json` |
| `rushdino workflow run resume <id> [--json]` | Resume a paused Workflow run | `rushdino workflow run resume run-id --json` |
| `rushdino workflow run cancel <id> [--json]` | Cancel a Workflow run | `rushdino workflow run cancel run-id --json` |
| `rushdino workflow run retry <id> [--json]` | Retry a failed Workflow run within saved limits | `rushdino workflow run retry run-id --json` |

Main drafts Workflow definitions for operator approval. Select a definition when creating a Task; `workflow run get` and recovery commands use a Workflow run ID.

---

## Projects, skills, config and runs

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino project list\|get <id> [--json]` | List or show projects | `rushdino project list --json` |
| `rushdino project create --name <n> [...]` | **Main.** Create a project | `rushdino project create --name Docs --path ~/docs --json` |
| `rushdino project update <id> [...]` | **Main.** Change name, description or folder | `rushdino project update p1 --name Notes` |
| `rushdino project delete <id>` | **Main.** Delete a project | `rushdino project delete p1` |
| `rushdino project checks [--dir <path>] [--json]` | The format, type, lint and test commands that verify code in any folder, fast ones first, each with its `cwd`; works without the server | `rushdino project checks --dir crates/api --json` |
| `rushdino repo map [--dir <path>] [--query <words>] [--budget <tokens>] [--json]` | Outline a code folder within a token budget: folders with file counts, then the most relevant files with their functions, types and methods and line numbers; works without the server | `rushdino repo map --query "billing invoice"` |
| `rushdino repo symbol <name> [--dir <path>] [--refs] [--json]` | Where a function or type is defined, and with `--refs` every use, as `path:line` | `rushdino repo symbol Config::load --refs` |
| `rushdino repo status [--dir <path>] [--json]` / `rushdino repo diff [<path>] [--staged]` | Branch, upstream, changed files, diff stat and recent commits; a bounded diff | `rushdino repo diff src/lib.rs` |
| `rushdino process start [--dir <path>] [--name <n>] [--max-lifetime <secs>] -- <command…>` | Run a long-running command (dev server, watcher) in the server, under the caller's fence and risk check; never `&` in `bash` | `rushdino process start --name dev -- npm run dev` |
| `rushdino process wait <id\|name> [--for-output <regex>] [--timeout <secs>]` / `logs <id\|name> [--tail N] [--since <cursor>] [--follow-for <secs>] [--grep <regex>]` / `list` / `status` / `stop` | Wait for a ready line (exits 1 if the process ends first or time runs out), read bounded output, stop the process group | `rushdino process wait dev --for-output "listening on"` |
| `rushdino skill list\|catalog [--json]` | **Main.** Installed or installable skills | `rushdino skill list --json` |
| `rushdino skill get <name> [--json]` | **Main.** A skill and its instructions | `rushdino skill get agent-cli` |
| `rushdino skill install --name <n> --description <d> [--file <path>]` | **Main.** Install or replace a skill; instructions from the file or stdin | `rushdino skill install --name notes --description "Take notes" --file SKILL.md` |
| `rushdino skill remove <name>` | **Main.** Remove a skill | `rushdino skill remove notes` |
| `rushdino config get [<key>]` | **Main.** All of `config.toml`, or one dotted key; secrets read as `***` | `rushdino config get agent.model_selection` |
| `rushdino config set <key> <value>` | **Main.** Change one key; the value is JSON, else text. Only model, thinking, iteration, `dreaming`, `knowledge_graph`, `prompt`, `bootstrap`, `experiments` and `compaction` keys; others are the operator's | `rushdino config set agent.thinking_level high` |
| `rushdino run list [--state <s>] [--limit N] [--json]` | Recent runs of the sessions you see (`session list`); any other run is not found | `rushdino run list --state failed --json` |
| `rushdino run get\|wait\|abort <id> [--json]` | Inspect or wait for a run; **Main** also aborts one | `rushdino run wait r1 --finished --json` |
| `rushdino env create --project <id> [--folder <id>] [--base <ref>]` / `list` / `get <id>` / `start <id>` / `stop <id>` / `logs <id> [--service <s>]` / `rm <id>` | **Main.** A Project's worktree Environments and their services; handing one off is the operator's | `rushdino env create --project p1 --json` |
| `rushdino run start --message <text> [--project <id> \| --conversation <id>] [...]` | **Main.** Start a run, in a Project or a session; Main in a Project only there | `rushdino run start --message "Summarize today" --json` |
| `rushdino task list [--project <id>] [--json]` | Tasks, optionally for one project | `rushdino task list --project p1 --json` |
| `rushdino task get <id> [--json]` | A task with its phases and batches | `rushdino task get t1 --json` |
| `rushdino task create --project <id> --title <t> --request <r> --criterion <c> [...]` | Draft a task; repeat `--criterion`; request and criteria follow the Task definition in `workflow-orchestration`; `--selection auto\|pinned\|adaptive`, `--process <id>` | `rushdino task create --project p1 --title "Price page" --request "..." --criterion "Lists three plans" --json` |
| `rushdino task command <id> start\|resume\|cancel` | Drive a task | `rushdino task command t1 start` |
| `rushdino task delete <id> [--json]` | Hide a settled Task while retaining its history | `rushdino task delete t1 --json` |
| `rushdino workflow list [--json]` | **Main.** List Workflow definitions | `rushdino workflow list --json` |
| `rushdino workflow create\|update [<id>] --file <json>` | **Main.** Draft a Workflow; the operator approves it in the app | `rushdino workflow create --file review.json --json` |
| `rushdino project spec list\|get --project <id> [<slug>]` | A project's Specs | `rushdino project spec list --project p1 --json` |
| `rushdino project spec draft --project <id> <slug> [--title <t>] --file <md>` | Open or replace a Spec's draft | `rushdino project spec draft --project p1 login --title Login --file login.md --json` |
| `rushdino project spec submit --project <id> <slug>` | Send a Spec's draft for the operator's approval | `rushdino project spec submit --project p1 login --json` |
| `rushdino session search <query> [--project <id>]` | Search past conversations. Inside a Project: that Project's and general conversations, never another Project's; outside: all of them. Each result has a `layer` (`project` with `projectName`, or `global`) | `rushdino session search "pricing decision" --json` |
| `rushdino memory search <query> [--layer all\|project\|global] [--project <id>]` | Search Memory in labelled layers: `project` (inside a Project: that Project only; wins for its work) or `projects` (outside any Project: one layer per Project), and `global` (the user across all work). An agent inside a Project always reads its own Project's layer | `rushdino memory search oolong --layer global --json` |
| `rushdino knowledge search <query> [--project <id>]` | Search Knowledge: `documents` (a Project's files, sources of truth) and `facts` (derived by the knowledge graph, may be stale; a document wins). Layers: `project` inside a Project, `projects` (one per Project) outside, and `global` (facts only) | `rushdino knowledge search pricing --json` |

- A server error exits 1 with the error on stderr.
- `project delete`, `agent delete`, `task delete`, `workflow delete`, `skill remove` and `env rm` use the existing destructive-command check.

---

## Configure (credential flags)

Set API keys and add provider profiles non-interactively. Multiple key flags can be combined in one command.

| Flag | Effect |
|------|--------|
| `--openai-key <key>` | OpenAI API key |
| `--anthropic-key <key>` | Anthropic API key |
| `--brave-api-key <key>` | Brave Search API key |
| `--gemini-key <key>` | Google Gemini API key |
| `--typesafe-key <key>` | TypeSafe API key for Jev |
| `--model-selection <auto\|manual>` | `auto`: Jev picks each message's model and effort (needs a TypeSafe key); `manual`: runs use the model picked in Main chat |
| `--provider <ollama\|openai\|anthropic\|openrouter\|opencode\|vercel>` | Add a provider profile; with `--model`, `--base-url`, `--name` and `--api-key-stdin` |

Pass `--model` with `--provider` to set the model Main chat runs on that profile; without it, choose a model in Main chat before chatting. Restart the server (`rushdino restart`) for changes to take effect.

Configure Telegram connections and the bot token in the native app's Telegram settings.

Example:
```bash
rushdino configure --openai-key sk-... --anthropic-key ant-...
rushdino configure --provider ollama --model qwen3:8b
```
Output: `✔ Credentials saved.` / `✔ Added provider profile ...`

> **Security policy:** Agents cannot read credential files directly (`credentials.toml`, `.env`).
> All credential management must go through `rushdino configure`. The CLI writes to the
> secure store on behalf of the agent — the agent never sees the stored values.

---

## Error handling

- Non-zero exit code = failure
- Error message is printed to **stderr**
- Use `--json` for structured output; check exit code to detect failures in scripts
