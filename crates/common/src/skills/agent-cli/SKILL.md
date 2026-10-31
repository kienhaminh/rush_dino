---
name: agent-cli
description: Use RushDino's documented commands and the rushdino CLI to manage projects and their folders, sessions, cron jobs, workflows, skills, config and runs. Use this skill whenever you need to link a folder to a project, spawn sessions, schedule work, inspect workflow status, or manage projects, skills, settings or runs.
---

RushDino has two command surfaces. Check the catalog first; use the older CLI table below only for what the catalog does not cover.

## Documented commands: the catalog is the source of truth

The `command` tool runs every documented command. Discover before you act:

1. `{"commandId":"catalog.list","contractVersion":1,"arguments":{}}` lists the scopes and the commands you can run now.
2. `{"commandId":"catalog.list","contractVersion":1,"arguments":{"scope":"project"}}` lists one scope's commands.
3. `{"commandId":"catalog.describe","contractVersion":1,"arguments":{"commandId":"project.folder.link"}}` returns a command's inputs, effects, preconditions and completion signals.
4. Run it: `{"commandId":"project.folder.link","contractVersion":1,"arguments":{"projectId":"proj_…","path":"/abs/folder"}}`.

The same commands run from a shell as `rushdino <scope> <action> --<flag> <value>`, for example `rushdino project folder link --project-id proj_… --path /abs/folder`; `rushdino <scope> --help` lists a scope's commands. Report a change as done only when the result has `"status":"succeeded"` and its completion signal holds. If no listed command fits, say so; never claim a change you did not make.

Projects and their folders (`project.*`), files, workspaces, processes, artifacts and the host (`machine.*`) are documented there and are not repeated below. `project.folder.unlink` needs the user's OK first, even when you run it from a shell.

## Older CLI commands and tools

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
