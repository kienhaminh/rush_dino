---
name: agent-cli
description: Use the rushdino CLI to manage sessions, cron jobs, workflows, projects, skills, config and runs. Use this skill whenever you need to spawn sessions, schedule work, inspect workflow status, or manage projects, skills, settings or runs.
---

You manage your operational lifecycle through the `rushdino` CLI via the `bash` tool. Always pass `--json` for machine-readable output. Use the CLI for sessions, cron scheduling, workflows, projects, skills, config and runs. Use tools for memory, files, and web access.

## CLI vs Tool

| Need | How |
|---|---|
| Spawn a session with an agent | `rushdino sessions spawn --agent <id> --prompt <text> --json` |
| Check session run history | `rushdino sessions history <id> --json` |
| Schedule recurring work | `rushdino cron create --schedule <expr> --prompt <text> --json` |
| Pause / resume a cron job | `rushdino cron pause <id>` / `rushdino cron resume <id>` |
| Trigger a cron job now | `rushdino cron trigger <id> --json` |
| List cron jobs | `rushdino cron list --json` |
| Inspect workflows | `rushdino workflow list --json` / `rushdino workflow get <id> --json` |
| Recover a workflow | `rushdino workflow pause|resume|cancel|retry <id> --json` |
| List agents | `rushdino agents list --json` |
| Manage projects | `rushdino projects list\|get\|create\|update\|delete ... --json` |
| Install / remove a skill | `rushdino skills install --name <n> --description <d> --file <path>` / `rushdino skills remove <n>` |
| Read / change a setting | `rushdino config get <key>` / `rushdino config set <key> <value>` |
| Check or stop a run | `rushdino runs list --json` / `rushdino runs wait <id> --json` / `rushdino runs abort <id>` |
| Search / write memory | use `memory_search`, `memory_write` tools |
| Read / write / edit files | use `read`, `write`, `edit` tools |
| Web search / fetch | use `web_search`, `web_fetch` tools |

## Command Reference

### Sessions

```
rushdino sessions list [--json]
rushdino sessions create --title <title> [--json]
rushdino sessions get <id> [--json]
rushdino sessions message <id> <text> [--json]
rushdino sessions spawn --agent <id> --prompt <text> [--json]
rushdino sessions history <id> [--limit N] [--json]
rushdino sessions archive <id>
rushdino sessions delete <id>
```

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

Create and start durable Workflows through the `workflow` tool. Use the CLI only to inspect state or recover a failed or paused Workflow.

### Agents

```
rushdino agents list [--json]
rushdino agents get <id> [--json]
rushdino agents create --name <name> --description <text> [--prompt <text>] [--tools <list>] [--json]
rushdino agents assign <id> --message <text> [--json]
rushdino agents handoff --from <id> --to <id> --message <text> [--json]
```

### Projects

```
rushdino projects list [--json]
rushdino projects get <id> [--json]
rushdino projects create --name <name> [--description <text>] [--path <dir>] [--daily-usd-cap <usd>] [--json]
rushdino projects update <id> [--name <name>] [--description <text>] [--path <dir>] [--daily-usd-cap <usd> | --no-daily-usd-cap] [--json]
rushdino projects delete <id> [--json]
```

### Skills

```
rushdino skills list [--json]
rushdino skills get <name> [--json]
rushdino skills catalog [--json]
rushdino skills install --name <name> --description <text> [--file <path>] [--tools a,b] [--json]
rushdino skills remove <name> [--json]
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
rushdino runs list [--state <state>] [--limit N] [--json]
rushdino runs get <id> [--json]
rushdino runs start --message <text> [--project <id>] [--session <id>] [--profile <id>] [--model <name>] [--json]
rushdino runs wait <id> [--timeout-ms N] [--finished] [--json]
rushdino runs abort <id> [--json]
```

### Errors and approval

- A server error exits 1 with the error on stderr.
- `rushdino projects delete`, `rushdino skills remove`, `rushdino config set security.*`, `rushdino kill-switch release`, `rushdino reset` and `rushdino uninstall` need the user's OK: the `bash` tool asks before the command runs. Run them only when the user asked for that change.
