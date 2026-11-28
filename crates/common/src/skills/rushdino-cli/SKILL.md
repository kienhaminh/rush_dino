---
name: rushdino-cli
description: Use the rushdino CLI to manage RushDino system operations. Covers session management, images, sending messages to agents, and managing skills, config and runs. Use when you need to interact with the RushDino system programmatically rather than through tool calls.
metadata:
  category: system
  tags: rushdino, cli, sessions, images, skills, config, runs
---

# rushdino CLI Reference

Use the `bash` tool to invoke these commands. Discover current contracts with `rushdino catalog list --json`, `rushdino catalog describe --command-id <scope.operation> --json` and command `--help`. Run catalog commands return one JSON envelope on stdout by default; older commands use `--json` where documented. Config and skill management below have not migrated to the catalog contract.

For Run result interpretation and recovery after an unknown result, load `agent-cli` and follow its “Runs” section. Full argument syntax belongs to the live catalog/help, not this reference.

From an agent's shell the CLI runs as that agent. Rows marked **Main** run only from Main's own shell (in its own interactive chat); a teammate or background session gets 403 `operator_only` from them, so ask Main or the user. A background session (a UI action) only reads: a command that changes anything gets 403 `read_only`. Credentials and provider keys, `security.*` and the other settings that bound agents are the operator's alone: everyone gets `operator_only`, so ask the user to do them in the app.

---

## Sessions

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino session list [--json]` | List sessions; they are the user's and Main's, and only Main sees them (recall past talk with `session search`) | `rushdino session list --json` |
| `rushdino session get <id> [--json]` | Get session details | `rushdino session get abc123 --json` |
| `rushdino session history <id> [--limit N] [--json]` | **Main.** A session's latest runs | `rushdino session history abc123 --json` |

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
| `rushdino agent list [--json]` | List all bots | `rushdino agent list --json` |
| `rushdino agent get <id> [--json]` | Get SQLite details for a specific bot (including `main`) | `rushdino agent get agent-id --json` |
| `rushdino agent assign <id> --message <text> [--model-tier fast\|balanced\|deep] [--json]` | Enqueue work for a bot from CLI (prefer `message_agent` tool inside turns) | `rushdino agent assign stego --message "Sources for the price page?" --json` |
| `rushdino agent handoff --from <from> --to <to> --message <text> [--json]` | Record a peer handoff between bots | `rushdino agent handoff --from stego --to rex --message "Review ready"` |
| `rushdino agent delete <id> [--json]` | **Main.** Delete a teammate's definition | `rushdino agent delete scout --json` |
| `rushdino capabilities [--json]` | List installed local CLIs and configured providers | `rushdino capabilities --json` |
| `rushdino space list [--json]` | List available Spaces | `rushdino space list --json` |
| `rushdino build list\|get\|update\|repos [--json]` | Inspect and update Space Build sessions and tracked repos (`/spaces/build`) | `rushdino build update sess-123 --status building` |
| `rushdino research projects\|list\|get\|update\|run add\|run update\|paper add [--json]` | Inspect Research experiments and record their runs, metrics and papers (`/spaces/research`) | `rushdino research run update run-1 --done 26 --metric success=75.1` |
| `rushdino task list\|get\|create\|update\|dispatch\|delete [--json]` | Manage Kanban cards on the shared Bot Board (`/board`) | `rushdino task create --title "Audit diffs" --agent reviewer --json` |

---


---

## Processes, skills, config and runs

| Command | Purpose | Example |
|---------|---------|---------|
| `rushdino process start [--dir <path>] [--name <n>] [--max-lifetime <secs>] -- <command…>` | Run a long-running command (dev server, watcher) in the server, under the caller's fence and risk check; never `&` in `bash` | `rushdino process start --name dev -- npm run dev` |
| `rushdino process wait <id\|name> [--for-output <regex>] [--timeout <secs>]` / `logs <id\|name> [--tail N] [--since <cursor>] [--follow-for <secs>] [--grep <regex>]` / `list` / `status` / `stop` | Wait for a ready line (exits 1 if the process ends first or time runs out), read bounded output, stop the process group | `rushdino process wait dev --for-output "listening on"` |
| `rushdino skill list\|catalog [--json]` | **Main.** Installed or installable skills | `rushdino skill list --json` |
| `rushdino skill get <name> [--json]` | **Main.** A skill and its instructions | `rushdino skill get agent-cli` |
| `rushdino skill install --name <n> --description <d> [--file <path>]` | **Main.** Install or replace a skill; instructions from the file or stdin | `rushdino skill install --name notes --description "Take notes" --file SKILL.md` |
| `rushdino skill remove <name>` | **Main.** Remove a skill | `rushdino skill remove notes` |
| `rushdino config get [<key>]` | **Main.** All of `config.toml`, or one dotted key; secrets read as `***` | `rushdino config get agent.thinking_level` |
| `rushdino config set <key> <value>` | **Main.** Change one key; the value is JSON, else text. Only model, thinking, iteration, `dreaming`, `prompt`, `bootstrap` and `compaction` keys; others are the operator's | `rushdino config set agent.thinking_level high` |
| `rushdino run list [--state <s>] [--limit N] [--json]` | Recent runs of the sessions you see (`session list`); any other run is not found | `rushdino run list --state failed --json` |
| `rushdino run abort <id> [--json]` | **Main.** Abort a run (older CLI) | `rushdino run abort r1 --json` |
| `rushdino session search <query>` | Search past conversations | `rushdino session search "pricing decision" --json` |
| `rushdino memory search <query>` | Search Memory: distilled records, Observations not yet consolidated, and memory-file excerpts | `rushdino memory search "currency" --json` |

- Run start/get/wait use the catalog contract.
- `agent delete` and `skill remove` are enforced by the server's **Main** route tier (operator or Main only; refused as `operator_only` for teammates and background runs).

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
| `--provider <openai\|anthropic\|openrouter\|opencode\|vercel>` | Add a provider profile; with `--model`, `--base-url`, `--name` and `--api-key-stdin` |

Pass `--model` with `--provider` to set the model Main chat runs on that profile; without it, choose a model in Main chat before chatting. Restart the server (`rushdino restart`) for changes to take effect.

Example:
```bash
rushdino configure --openai-key sk-... --anthropic-key ant-...
printf %s "$OPENROUTER_API_KEY" | rushdino configure --provider openrouter --model openrouter/auto --api-key-stdin
```
Output: `✔ Credentials saved.` / `✔ Added provider profile ...`

> **Security policy:** Agents cannot read credential files directly (`credentials.toml`, `.env`).
> All credential management must go through `rushdino configure`. The CLI writes to the
> secure store on behalf of the agent — the agent never sees the stored values.

---

## Error handling

- Run catalog operations return their envelope on stdout, including errors. Read status, data and error; `accepted` is pending, `unknown` requires reconciliation, and command `succeeded` is not proof of work success. Inspect `data.run.outcome`.
- For older commands, use `--json` where documented and inspect the exit code and stderr according to their help.
