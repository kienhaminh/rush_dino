---
name: rushdino-cli
description: Use the rushdino CLI to manage RushDino system operations. Covers session management, sending messages to agents, recovering workflows and calling any server route with rushdino api. Use when you need to interact with the RushDino system programmatically rather than through tool calls.
metadata:
  category: system
  tags: rushdino, cli, sessions, workflows, api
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

## Any server route

Every feature the server exposes (projects, experiments, suites, promotions, skills, MCP, traces, logs, metrics, limits, runs, input requests and more) is reachable through one command:

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino api routes [--json]` | List every route: method, path, purpose, `danger` | `rushdino api routes --json` |
| `rushdino api <METHOD> <PATH> [--json]` | Call a route with a signed request | `rushdino api GET /api/projects --json` |
| `... --data <json>` | Send a JSON body | `rushdino api POST /api/projects --data '{"name":"Docs"}' --json` |
| `... --data-stdin` | Read the JSON body from stdin | `echo '{"name":"Docs"}' \| rushdino api POST /api/projects --data-stdin` |

- Only `/api/...` paths; `--json` prints `{"status": <code>, "body": <response>}`, otherwise the raw body.
- A 4xx or 5xx exits 1 with the error on stderr.
- A call that changes credentials, deletes data, releases the kill switch or changes security settings is refused with exit 2 unless `--yes` is passed; `api routes` marks these routes with a `danger`. The kill switch and config routes are judged on the body: engaging the switch, or a config patch without a `security` key, goes through. Pass `--yes` only when the user asked for that change; the `bash` tool then asks the user before the command runs.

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
| `--provider <ollama\|openai\|anthropic\|openrouter>` | Add a provider profile; with `--model`, `--base-url`, `--name` and `--api-key-stdin` |

The first profile added becomes the chat choice. Restart the server (`rushdino restart`) for changes to take effect.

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
