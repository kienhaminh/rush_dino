---
name: rushdino-cli
description: Use the rushdino CLI to manage RushDino system operations. Covers session management, sending messages to agents, recovering workflows, and managing projects, skills, config and runs. Use when you need to interact with the RushDino system programmatically rather than through tool calls.
metadata:
  category: system
  tags: rushdino, cli, sessions, workflows, projects, skills, config, runs
---

# rushdino CLI Reference

Use the `bash` tool to invoke these commands. Add `--json` for machine-readable output — always use `--json` in automated or agentic contexts.

If the server is not running, commands exit non-zero with a clear error on stderr.

---

## Sessions

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino sessions list [--json]` | List all sessions | `rushdino sessions list --json` |
| `rushdino sessions create --title <title> [--json]` | Create a new session | `rushdino sessions create --title "Research task" --json` |
| `rushdino sessions get <id> [--json]` | Get session details | `rushdino sessions get abc123 --json` |
| `rushdino sessions message <id> <message> [--json]` | Send a message to a session | `rushdino sessions message abc123 "Start analysis" --json` |
| `rushdino sessions archive <id>` | Archive a session | `rushdino sessions archive abc123` |
| `rushdino sessions delete <id>` | Delete a session | `rushdino sessions delete abc123` |

---

## Agents

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino agents list [--json]` | List all available agents | `rushdino agents list --json` |
| `rushdino agents get <id> [--json]` | Get details for a specific agent | `rushdino agents get agent-id --json` |

---

## Workflow recovery

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino workflow list [--json]` | List durable Workflows | `rushdino workflow list --json` |
| `rushdino workflow get <id> [--json]` | Inspect a Workflow and its attempts | `rushdino workflow get workflow-id --json` |
| `rushdino workflow pause <id> [--json]` | Pause a running Workflow | `rushdino workflow pause workflow-id --json` |
| `rushdino workflow resume <id> [--json]` | Resume a paused Workflow | `rushdino workflow resume workflow-id --json` |
| `rushdino workflow cancel <id> [--json]` | Cancel a Workflow | `rushdino workflow cancel workflow-id --json` |
| `rushdino workflow retry <id> [--json]` | Retry a failed Workflow within saved limits | `rushdino workflow retry workflow-id --json` |

Create and start durable Workflows through the `workflow` tool; the CLI is for inspection and recovery.

---

## Projects, skills, config and runs

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino projects list\|get <id> [--json]` | List or show projects | `rushdino projects list --json` |
| `rushdino projects create --name <n> [...]` | Create a project | `rushdino projects create --name Docs --path ~/docs --json` |
| `rushdino projects update <id> [...]` | Change name, description or folder | `rushdino projects update p1 --name Notes` |
| `rushdino projects delete <id>` | Delete a project | `rushdino projects delete p1` |
| `rushdino skills list\|catalog [--json]` | Installed or installable skills | `rushdino skills list --json` |
| `rushdino skills get <name> [--json]` | A skill and its instructions | `rushdino skills get agent-cli` |
| `rushdino skills install --name <n> --description <d> [--file <path>]` | Install or replace a skill; instructions from the file or stdin | `rushdino skills install --name notes --description "Take notes" --file SKILL.md` |
| `rushdino skills remove <name>` | Remove a skill | `rushdino skills remove notes` |
| `rushdino config get [<key>]` | All of `config.toml`, or one dotted key | `rushdino config get agent.model_selection` |
| `rushdino config set <key> <value>` | Change one key; the value is JSON, else text | `rushdino config set agent.tool_evaluation true` |
| `rushdino runs list [--state <s>] [--limit N] [--json]` | Recent runs | `rushdino runs list --state failed --json` |
| `rushdino runs get\|wait\|abort <id> [--json]` | Inspect, wait for or abort a run | `rushdino runs wait r1 --finished --json` |
| `rushdino runs start --message <text> [...]` | Start a run | `rushdino runs start --message "Summarize today" --json` |
| `rushdino tasks list [--project <id>] [--json]` | Tasks, optionally for one project | `rushdino tasks list --project p1 --json` |
| `rushdino tasks get <id> [--json]` | A task with its phases and batches | `rushdino tasks get t1 --json` |
| `rushdino tasks create --project <id> --title <t> --request <r> --criterion <c> [...]` | Draft a task; repeat `--criterion`; `--selection auto\|pinned\|adaptive`, `--process <id>` | `rushdino tasks create --project p1 --title "Price page" --request "..." --criterion "Lists three plans" --json` |
| `rushdino tasks command <id> start\|pause\|resume\|cancel` | Drive a task | `rushdino tasks command t1 start` |
| `rushdino processes list [--json]` | The Workflow catalog | `rushdino processes list --json` |
| `rushdino processes create\|update [<id>] --file <json>` | Draft a Workflow; the operator approves it in the app | `rushdino processes create --file review.json --json` |
| `rushdino specs list\|get --project <id> [<slug>]` | A project's Specs | `rushdino specs list --project p1 --json` |
| `rushdino search history\|memory\|library <query> [--project <id>]` | Search past conversations, memory files or a project's library | `rushdino search history "pricing decision" --json` |

- A server error exits 1 with the error on stderr.
- `projects delete`, `skills remove` and `config set security.*` need the user's OK; the `bash` tool asks before they run.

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
