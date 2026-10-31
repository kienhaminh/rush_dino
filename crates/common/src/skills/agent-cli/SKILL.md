---
name: agent-cli
description: Use RushDino's documented commands and the rushdino CLI to manage projects and their folders, sessions, cron jobs, workflows, skills, config and runs. Use this skill whenever you need to link a folder to a project, spawn sessions, schedule work, inspect workflow status, or manage projects, skills, settings or runs.
---

RushDino has two command surfaces. Check the catalog first; use the older CLI table below only for what the catalog does not cover.

## Documented commands: the catalog is the source of truth

Run every command from the `bash` tool; it runs as you. Discover before you act:

1. `rushdino catalog list --json` lists the scopes and the commands you can run now.
2. `rushdino catalog list --scope project --json` lists one scope's commands.
3. `rushdino catalog describe --command-id project.folder.link --json` returns a command's inputs, effects, preconditions and completion signals.
4. Run it: `rushdino project folder link --project-id proj_… --path /abs/folder --json`.

`rushdino <scope> --help` lists a scope's commands. Report a change as done only when the result has `"status":"succeeded"` and its completion signal holds. If no listed command fits, say so; never claim a change you did not make.

Projects and their folders (`project.*`), files, workspaces, processes, artifacts and the host (`machine.*`) are documented there and are not repeated below. `project.folder.unlink` needs the user's OK first, even when you run it from a shell.

## Older CLI commands

Run these through the `bash` tool with `--json` for machine-readable output.

| Need | How |
|---|---|
| Spawn a session with an agent | `rushdino session spawn --agent <id> --prompt <text> --json` |
| Check session run history | `rushdino session history <id> --json` |
| Schedule recurring work | `rushdino cron create --schedule <expr> --prompt <text> --json` |
| Pause / resume a cron job | `rushdino cron pause <id>` / `rushdino cron resume <id>` |
| Trigger a cron job now | `rushdino cron trigger <id> --json` |
| List cron jobs | `rushdino cron list --json` |
| Inspect workflows | `rushdino workflow list --json` / `rushdino workflow get <id> --json` |
| Recover a workflow | `rushdino workflow pause|resume|cancel|retry <id> --json` |
| List agents | `rushdino agent list --json` |
| Create, rename or delete a project | `rushdino project create\|update\|delete ... --json` |
| Install / remove a skill | `rushdino skill install --name <n> --description <d> --file <path>` / `rushdino skill remove <n>` |
| Read / change a setting | `rushdino config get <key>` / `rushdino config set <key> <value>` |
| Check or stop a run | `rushdino run list --json` / `rushdino run wait <id> --json` / `rushdino run abort <id>` |
| Hand a coding task to a local coding agent | `rushdino session code --claude-code\|--opencode\|--pi --task <text> --dir <project> --json` |
| Generate an image | `rushdino image generate --prompt <text> --name <snake_case> --json` |
| Search memory, past conversations or a library | `rushdino memory search <q>`, `rushdino session search <q>`, `rushdino knowledge search <q> --project <id>`; Dreaming learns the rest |
| Read / write / edit files | use `read`, `write`, `edit` tools |
| Web search / fetch | use `web_search`, `web_fetch` tools |

## Command Reference

### Sessions

```
rushdino session list [--project <id> | --global] [--json]
rushdino session create --title <title> [--json]
rushdino session get <id> [--json]
rushdino session message <id> <text> [--json]
rushdino session spawn --agent <id> --prompt <text> [--json]
rushdino session history <id> [--limit N] [--json]
rushdino session archive <id>
rushdino session delete <id>
```

### Coding sessions

```
rushdino session code --claude-code|--opencode|--pi|--codex --task <text> [--dir <project>] [--resume <session-id>] [--timeout <secs>] [--json]
```

Runs one local coding agent in a project directory (default: the current directory) and waits until it ends; the result carries the agent's `sessionId`, `status`, the tools it used (`activity`) and its final answer (`result`). Pass `--resume <sessionId>` with the same runner to continue that session. The agent writes only in that directory, and a risky shell command it runs waits for the user's OK. Codex cannot run sessions yet. Default limit 1800 seconds; set the `bash` call's `timeoutSeconds` (up to 3600) above `--timeout`.

### Images

```
rushdino image generate --prompt <text> --name <snake_case> [--codex|--antigravity|--gemini] [--resolution 1K|2K|4K] [--aspect-ratio <w:h>] [--json]
```

Saves one PNG under the runtime home's `documents/images` and returns its `path` and `provider`. Without a backend flag it tries Codex, then Antigravity, then Gemini. Set the `bash` call's `timeoutSeconds` to 200 or more.

### Cron

```
rushdino cron list [--json]
rushdino cron get <id> [--json]
rushdino cron create --schedule <cron-expr> --prompt <text> [--agent <id>] [--json]
rushdino cron delete <id>
rushdino cron pause <id>
rushdino cron resume <id>
rushdino cron trigger <id> [--json]
rushdino cron runs <id> [--limit N] [--json]
```

Cron expression examples: `0 9 * * 1-5` (weekdays 9am), `*/30 * * * *` (every 30 min), `0 0 * * *` (midnight daily).

### Workflow inspection and recovery

```
rushdino workflow list [--json]
rushdino workflow get <id> [--json]
rushdino workflow pause <id> [--json]
rushdino workflow resume <id> [--json]
rushdino workflow cancel <id> [--json]
rushdino workflow retry <id> [--json]
```

Draft a Workflow with `rushdino workflow create --file <json>` (the operator approves it in the app) and run durable work as a Task (`rushdino task create`, then `rushdino task command <id> start`); load the workflow-orchestration skill first.

### Agents

```
rushdino agent list [--json]
rushdino agent get <id> [--json]
rushdino agent create --name <name> --description <text> [--prompt <text>] [--tools <list>] [--json]
rushdino agent assign <id> --message <text> [--json]
rushdino agent handoff --from <id> --to <id> --message <text> [--json]
rushdino agent delete <id> [--json]
```

### Projects

List and read projects, and link or unlink their folders, with the `project.*` commands from the catalog.

```
rushdino project create --name <name> [--description <text>] [--path <dir>] [--json]
rushdino project update <id> [--name <name>] [--description <text>] [--path <dir>] [--json]
rushdino project delete <id> [--json]
```

### Skills

```
rushdino skill list [--json]
rushdino skill get <name> [--json]
rushdino skill catalog [--json]
rushdino skill install --name <name> --description <text> [--file <path>] [--tools a,b] [--json]
rushdino skill remove <name> [--json]
```

`skills install` reads the instructions from `--file`, or from stdin when it is omitted.

### Config

```
rushdino config get [<key>]
rushdino config set <key> <value>
```

Keys are dotted paths into `config.toml`, such as `agent.model_selection`. `config set` reads the value as JSON (`true`, `3`, `["a"]`) and otherwise as text. Secrets are not config: set API keys with `rushdino configure`.

### Runs

```
rushdino run list [--state <state>] [--limit N] [--json]
rushdino run get <id> [--json]
rushdino run start --message <text> [--project <id>] [--session <id>] [--profile <id>] [--model <name>] [--json]
rushdino run wait <id> [--timeout-ms N] [--finished] [--json]
rushdino run abort <id> [--json]
```

### Errors and approval

- A server error exits 1 with the error on stderr.
- `rushdino project delete`, `rushdino project folder unlink`, `rushdino skill remove`, `rushdino config set security.*`, `rushdino kill-switch release`, `rushdino reset` and `rushdino uninstall` need the user's OK: the `bash` tool asks before the command runs. Run them only when the user asked for that change.
