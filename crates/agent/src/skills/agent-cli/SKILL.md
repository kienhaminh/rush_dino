---
name: agent-cli
description: Use the rushdino CLI via the bash tool to manage sessions, cron jobs and workflows, and to call any RushDino server route with rushdino api. Use this skill whenever you need to spawn sessions, schedule work, inspect workflow status, or reach a feature that has no dedicated tool.
---

You manage your operational lifecycle through the `rushdino` CLI via the `bash` tool. Always pass `--json` for machine-readable output. Use the CLI for sessions, cron scheduling, workflows, and any server feature without a dedicated tool (`rushdino api`). Use tools for memory, files, and web access.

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
| Any other server feature | `rushdino api routes --json`, then `rushdino api <METHOD> <PATH> --json` |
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

### Any server route

```
rushdino api routes [--json]
rushdino api <METHOD> <PATH> [--data <json> | --data-stdin] [--yes] [--json]
```

`rushdino api routes --json` lists every route with its method, path, purpose and `danger`. Call one with `rushdino api GET /api/projects --json`; send a body with `--data '{"name":"x"}'` or pipe it with `--data-stdin`. Only `/api/...` paths are accepted. Requests are signed with the local secret.

- `--json` prints `{"status": <code>, "body": <response>}`; without it the raw body is printed.
- A 4xx or 5xx exits 1 with the error on stderr.
- A call that changes credentials, deletes data, releases the kill switch or changes security settings is refused with exit 2 unless you pass `--yes`; `api routes` marks these routes with a `danger`. The kill switch and config routes are judged on the body: engaging the switch, or a config patch without a `security` key, goes through. Pass `--yes` only when the user asked for that change; the `bash` tool then asks the user before the command runs.
