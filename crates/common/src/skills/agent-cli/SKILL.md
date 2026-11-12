---
name: agent-cli
description: Use RushDino's documented commands and the rushdino CLI to work with projects and their folders, sessions, cron jobs, workflows, tasks, specs, background processes and runs. Use this skill whenever you need to link a folder to a project, start a turn in a session, schedule work, inspect workflow status, or start and follow runs.
---

RushDino has two command surfaces. Check the catalog first; use the older CLI table below only for what the catalog does not cover. Task and Run catalog commands return one JSON envelope on stdout by default; use `--json` only on older commands that document it. Config and skill management still use the older CLI.

## Documented commands: the catalog is the source of truth

Run every command from the `bash` tool; it runs as you. Discover before you act:

1. `rushdino catalog list --json` lists the scopes and the commands you can run now.
2. `rushdino catalog list --scope project --json` lists one scope's commands.
3. `rushdino catalog describe --command-id project.folder.link --json` returns a command's inputs, effects, preconditions and completion signals.
4. Run it: `rushdino project folder link --project-id proj_… --path /abs/folder --json`.

Your shell's `rushdino` runs as you, never as the operator. Who may run what:

- **Every agent:** the commands below and the catalog's.
- **Main only** (in its own chat, not delegated): `project create|update|delete`, `agent create|delete|assign|handoff`, `skill list|catalog|get|install|remove`, `session history`, `run start`, `run abort`, `env`, `workflow list|get|create|update` (Workflow definitions) and `config get|set`. Config reads show secrets as `***`; `config set` takes only model, thinking, iteration, `dreaming`, `knowledge_graph`, `prompt`, `bootstrap`, `experiments` and `compaction` keys. Main in a Project acts only on that Project. Teammates, delegates, Project agents, Workflow sessions and scheduled turns get 403 `operator_only` from these (`turn_forbidden` from `run start`): ask Main or the user.
- **Sessions and runs:** `session list|get` and `run list|get|wait` show the user's general sessions and their runs only to Main; any other agent sees only its own Project's (none outside a Project, the rest not found). Recall past talk with `session search` instead.
- **Background sessions** (UI actions) only read: anything that changes something gets 403 `read_only`.
- **The operator only:** credentials and provider keys, `security.*` and other settings that bound agents (fence, Jev, Telegram users, providers, MCP servers), approving drafts, Specs and Workflows, Environment handoff and releasing the kill switch. Everyone gets 403 `operator_only`: ask the user to do them in the app.

`rushdino <scope> --help` lists a scope's commands. Read `catalog describe` or the command's `--help` for its full current syntax and schema. Report completion from the command's completion signals, not status alone: Run admission and observation are not work completion (see below). If no listed command fits, say so; never claim a change you did not make.

Projects and their folders (`project.*`), files, workspaces, processes, artifacts and the host (`machine.*`) are documented there and are not repeated below. `project.folder.unlink` needs the user's OK first, even when you run it from a shell.

## Older CLI commands

Run these through the `bash` tool with `--json` where documented for machine-readable output. Task and Run catalog operations belong to the section below, not this table.

| Need | How |
|---|---|
| Hand work to a teammate | `rushdino agent message <to> --message <text>`; Main only: `rushdino agent assign <id> --message <text> [--model-tier fast\|balanced\|deep] --json` |
| Schedule recurring work | `rushdino cron create --schedule <expr> --prompt <text> --json`; for a Workflow Task add `--project <id> --workflow <id> --criterion <text>` |
| Pause / resume a cron job | `rushdino cron pause <id>` / `rushdino cron resume <id>` |
| Trigger a cron job now | `rushdino cron trigger <id> --json` |
| List cron jobs | `rushdino cron list --json` |
| List Workflow runs | `rushdino workflow run list --json` |
| Inspect a Workflow definition / run | `rushdino workflow get <id> --json` / `rushdino workflow run get <run-id> --json` |
| Recover a workflow | `rushdino workflow run pause|resume|cancel|retry <id> --json` |
| List agents | `rushdino agent list --json` |
| Find the checks that verify code in a folder | `rushdino project checks [--dir <path>] --json` |
| Outline a code folder, find a symbol, see git state | `rushdino repo map [--query <words>] --json` / `rushdino repo symbol <name> --refs --json` / `rushdino repo status --json` |
| Run a dev server, watcher or long test in the background | `rushdino process start --name <n> -- <command>`, then `process wait <n> --for-output <regex>`, `process logs <n>`, `process stop <n>` |
| Generate an image | `rushdino image generate --prompt <text> --name <snake_case> --json` |
| Search memory, past conversations or a library | `rushdino memory search <q>`, `rushdino session search <q>`, `rushdino knowledge search <q> --project <id>`; Dreaming learns the rest |
| Read / write / edit files | use `read`, `write`, `edit` tools |
| Web search / fetch | use `web_search`, `web_fetch` tools |

## Command Reference

### Sessions

```
rushdino session list [--project <id> | --global] [--json]
rushdino session get <id> [--json]
rushdino session search <query> [--json]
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
rushdino cron create --schedule <cron-expr> --project <id> --workflow <id> --prompt <text> --criterion <text> [--criterion <text>...] [--title <text>] [--json]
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
rushdino workflow run list [--json]
rushdino workflow run get <run-id> [--json]
rushdino workflow run pause <run-id> [--json]
rushdino workflow run resume <run-id> [--json]
rushdino workflow run cancel <run-id> [--json]
rushdino workflow run retry <run-id> [--json]
```

Main drafts a Workflow definition with `rushdino workflow create --file <json>` for operator approval. Select it when creating a Task, then start the Task. `workflow get` takes a definition ID; `workflow run get` and recovery commands take a Workflow run ID. Load the workflow-orchestration skill first.

### Agents

For `agent assign`, Main selects `--model-tier` for the task: `fast` for routine work (the default), `balanced` for substantial work, or `deep` for unusually difficult reasoning or complex work.

```
rushdino agent list [--json]
rushdino agent get <id> [--json]
rushdino agent message <to> --message <text> [--json]
rushdino agent inbox [--json]
```

### Projects

List and read projects, and link or unlink their folders, with the `project.*` commands from the catalog.

```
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

### Tasks and Runs: discover, act, reconcile

- A Task owns a durable brief and Workflow; a Run is one agent execution. Discover `task.list|get|create|update|delete|start|resume|cancel` and `run.start|get|wait` through `rushdino catalog describe --command-id <scope.operation> --json`. Use the returned schema and help rather than guessing flags from older CLI commands.
- Supply arguments either as typed flags or as one `--args-json` object, never both. Resource IDs are `arguments.id` (`--id`), not positional IDs or envelope `taskId`. Request identity is metadata supplied with `--request-id`, outside the argument object. These operations need no `--json`.
- For Task changes, retain the request identity and original payload. Read the Task's `version` and pass it as `expectedVersion` for update, delete, start, resume or cancel. On a version conflict, inspect and decide whether a new action is appropriate; do not silently fetch a newer version and reapply. After `unknown`, reconcile the identical request instead of inventing a new identity. A missing ordinary get after deletion does not prove the deletion never happened. Load `workflow-orchestration` for the Task brief and recovery strategy.
- Main starts a Run with `run.start`; other agents ask Main via `rushdino agent message main --message <text>`. Keep the start request identity and payload before sending. `accepted` means durable admission, still pending. After `unknown`, retry the same identity and payload to reconcile admission, never start again with a new identity. A replay returns the original admission snapshot; observe its Run ID for current state.
- Run results live in `data.run` with `id`, `state`, `outcome` and `error`. Command `status: succeeded` means admission/observation completed, not that the Run succeeded. Only `outcome: success` supports reporting work success; `failure` and `aborted` are terminal but unsuccessful, and `pending` is unfinished.
- Use `rushdino run wait --id <run-id>` to wait for completion or intervention. The default `--until actionable` returns for terminal states or `awaiting_input`, `awaiting_approval` or `blocked`; handle intervention through the existing conversation/approval channel. Use `--until terminal` only when terminal state is needed. `--timeout-ms` accepts 0 through 60000 (default 25000). Deadline expiry returns `accepted` with the current snapshot, not completion or cancellation. After `unknown` (`data: null`), observe the same Run with get/wait again; a wait timeout or disconnect never aborts it.

For example, `rushdino run get --id <run-id>` reads current state; `rushdino run wait --args-json '{"id":"run_demo","until":"terminal","timeoutMs":25000}'` uses the object form. Run listing and abort remain older commands; discover their syntax separately with `--help`.

### Errors and approval

- For Task and Run catalog operations, read the stdout envelope's status, data and error even on non-zero exit; exit code alone cannot establish work success or whether an unknown mutation happened. Older commands document their own stderr/exit behavior.
- An operator-only call exits 1 with `operator_only`; ask the user instead of retrying.
- `rushdino project folder unlink` needs the user's OK: the `bash` tool asks before the command runs. Run it only when the user asked for that change.
