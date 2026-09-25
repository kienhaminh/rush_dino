---
name: rushdino-cli
description: Use the rushdino CLI to manage RushDino system operations. Covers session management, sending messages to agents, triggering workflows, and approving pending requests. Use when you need to interact with the RushDino system programmatically rather than through tool calls.
category: system
tags: rushdino, cli, sessions, workflows, approvals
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
| `rushdino workflow list [--json]` | List durable workflows | `rushdino workflow list --json` |
| `rushdino workflow get <id> [--json]` | Inspect a workflow and its attempts | `rushdino workflow get work-id --json` |
| `rushdino workflow pause <id> [--json]` | Pause a running workflow | `rushdino workflow pause work-id --json` |
| `rushdino workflow resume <id> [--json]` | Resume a paused workflow | `rushdino workflow resume work-id --json` |
| `rushdino workflow cancel <id> [--json]` | Cancel a workflow | `rushdino workflow cancel work-id --json` |
| `rushdino workflow retry <id> [--json]` | Retry a failed workflow within saved limits | `rushdino workflow retry work-id --json` |

Create and start durable Work through the `work` tool; the CLI is for inspection and recovery.

---

---

## Approvals

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino approvals list [--json]` | List pending approval requests | `rushdino approvals list --json` |
| `rushdino approvals approve <request-id> --session <session-id>` | Approve a request | `rushdino approvals approve req-id --session sess-id` |
| `rushdino approvals deny <request-id> --session <session-id>` | Deny a request | `rushdino approvals deny req-id --session sess-id` |

---

## Configure (credential flags)

Set API keys and tokens non-interactively. Multiple flags can be combined in one command.

| Flag | Credential set |
|------|----------------|
| `--openai-key <key>` | OpenAI API key |
| `--anthropic-key <key>` | Anthropic API key |
| `--brave-api-key <key>` | Brave Search API key |
| `--gemini-key <key>` | Google Gemini API key |
| `--telegram-token <token>` | Telegram bot token |
| `--discord-token <token>` | Discord bot token |

Example:
```bash
rushdino configure --openai-key sk-... --anthropic-key ant-...
```
Output: `✔ Credentials saved.`

> **Security policy:** Agents cannot read credential files directly (`credentials.toml`, `.env`).
> All credential management must go through `rushdino configure`. The CLI writes to the
> secure store on behalf of the agent — the agent never sees the stored values.

---

## Error handling

- Non-zero exit code = failure
- Error message is printed to **stderr**
- Use `--json` for structured output; check exit code to detect failures in scripts
