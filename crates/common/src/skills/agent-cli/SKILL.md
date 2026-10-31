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
| Find the checks that verify code in a folder | `rushdino project checks [--dir <path>] --json` |
| Outline a code folder, find a symbol, see git state | `rushdino repo map [--query <words>] --json` / `rushdino repo symbol <name> --refs --json` / `rushdino repo status --json` |
| Run a dev server, watcher or long test in the background | `rushdino process start --name <n> -- <command>`, then `process wait <n> --for-output <regex>`, `process logs <n>`, `process stop <n>` |
| Install / remove a skill | `rushdino skill install --name <n> --description <d> --file <path>` / `rushdino skill remove <n>` |
| Read / change a setting | `rushdino config get <key>` / `rushdino config set <key> <value>` |
| Check or stop a run | `rushdino run list --json` / `rushdino run wait <id> --json` / `rushdino run abort <id>` |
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
rushdino project checks [--dir <path>] [--json]
```

`project checks` lists the format, type, lint and test commands for any folder, in a Project or not, without the server: `checks` holds `{name, command, cwd, kind, source}`, `fast` ones first; `origin` says whether they come from the repository's instructions (AGENTS.md, CLAUDE.md, CONTRIBUTING.md) or its manifests. Run each in its `cwd`.

### Repository context

Answered in the CLI process for any folder (default: the current one), without the server:

```
rushdino repo map [--dir <path>] [--query <words>] [--budget <tokens>] [--json]
rushdino repo symbol <name> [--dir <path>] [--refs] [--json]
rushdino repo status [--dir <path>] [--json]
rushdino repo diff [<path>] [--staged] [--dir <path>] [--json]
```

- `repo map` outlines the folder within `--budget` tokens (default 2000, at most 32000): `folders` (`{path, files}`), then `files` most relevant first (matching `--query`, changed in the working tree or recent commits, entry points, shallow, not tests), each with `symbols` (`{name, kind, line, signature, parent?}`: functions, types, impls, classes and methods of Rust, TypeScript/JavaScript, Python, Go and Swift). `filesOmitted` and `symbolsOmitted` say what the budget left out. Files come from git (`.gitignore` honored) or a walk outside a repository; build output and dependencies are skipped.
- `repo symbol` returns `definitions` and, with `--refs`, `references` (whole-word uses, definitions excluded, at most 200 of `referencesTotal`), each `{path, line, text}`; definitions add `kind` and `parent`. `Type::method` or `Type.method` narrows definitions to that type.
- `repo status` returns `branch` (null when detached), `head`, `upstream`, `ahead`, `behind`, `staged`, `unstaged`, `untracked`, `conflicted` (each `{total, files: [{path, status, from?}]}`, 50 listed), `stagedStat` and `unstagedStat` (`{files, insertions, deletions, perFile}`) and `recentCommits` (`{hash, author, date, subject}`, 10). Paths are relative to `root`, the repository's top folder.
- `repo diff` returns the unstaged diff (staged with `--staged`) of the repository or one path (relative to `--dir`; an untracked file shows as added) as `text`, cut at 64 KB with `truncated`.

### Background processes

A command that must keep running after the `bash` call (a dev server, a watcher, a long test run) goes to the server, never `&`, `nohup` or `disown` in `bash` (refused with a pointer here). It runs in your workspace under the same fence and risk check as your `bash`, and stops after 4 hours, when your conversation is reset, on the kill switch or when the server stops.

```
rushdino process start [--dir <path>] [--name <name>] [--max-lifetime <secs>] [--json] -- <command…>
rushdino process list [--json]
rushdino process status <id|name> [--json]
rushdino process logs <id|name> [--tail N] [--since <cursor>] [--follow-for <secs>] [--grep <regex>] [--stream stdout|stderr] [--json]
rushdino process wait <id|name> [--for-output <regex>] [--timeout <secs>] [--since <cursor>] [--json]
rushdino process stop <id|name> [--json]
```

- `start` runs in `--dir` (default: the current directory); one word after `--` is run as a shell line (`-- 'cd web && npm run dev'`), several are quoted. It returns `{id, name, command, cwd, fenced, state, pid, startedAt, expiresAt, owner, cursor}`; `state` is `running`, `exited` (`exitCode`) or `killed` (`stopReason`: `stopped`, `kill_switch`, `lifetime`, `conversation_reset`, `server_shutdown`, `signal`). A name is unique among your running processes.
- `logs` returns `lines` (`{seq, stream, text}`), `next` (pass as `--since` to read on), `dropped` (asked-for lines the 2 MB / 20,000-line buffer already dropped) and `truncated` (more than one read's 500 lines or 64 KB after `next`). Without `--tail` or `--since` it returns the last 100 lines; `--follow-for` waits that long for new output first.
- `wait` returns `outcome`: `matched` (with `line`), `exited` or `timed_out`, plus the last 20 lines in `tail` when nothing matched; it exits 1 unless it matched (or, without `--for-output`, the process ended). It searches all kept output, so a line printed before the call still matches.
- `stop` sends SIGTERM to the process group and SIGKILL after 5 seconds. You see and stop only your own processes and your Project's.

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
