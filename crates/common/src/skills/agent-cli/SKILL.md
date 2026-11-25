---
name: agent-cli
description: Use RushDino's documented commands and the rushdino CLI to work with sessions, background processes and runs. Use this skill whenever you need to start a turn in a session, or start and follow runs.
---

RushDino has two command surfaces. Check the catalog first; use the older CLI table below only for what the catalog does not cover. Run catalog commands return one JSON envelope on stdout by default; use `--json` only on older commands that document it. Config and skill management still use the older CLI.

## Documented commands: the catalog is the source of truth

Run every command from the `bash` tool; it runs as you. Discover before you act:

1. `rushdino catalog list --json` lists the scopes and the commands you can run now.
2. `rushdino catalog list --scope machine --json` lists one scope's commands.
3. `rushdino catalog describe --command-id machine.status --json` returns a command's inputs, effects, preconditions and completion signals.
4. Run it: `rushdino machine status`.

Your shell's `rushdino` runs as you, never as the operator. Who may run what:

- **Every agent:** the commands below and the catalog's (`agent list|get|create|assign|handoff`, `capabilities`, `space list`, `memory search`, `session search`, `process`, `image`).
- **Main only** (in its own interactive chat): `agent delete`, `skill list|catalog|get|install|remove`, `session history`, `run start`, `run abort` and `config get|set`. Config reads show secrets as `***`; `config set` takes only model, thinking, iteration, `dreaming`, `prompt`, `bootstrap` and `compaction` keys. Teammates get 403 `operator_only` from these (`turn_forbidden` from `run start`): ask Main or the user.
- **Sessions and runs:** `session list|get` and `run list|get|wait` show the user's general sessions and their runs only to Main; any other agent sees none (not found). Recall past talk with `session search` instead.
- **Background sessions** (UI actions) only read: anything that changes something gets 403 `read_only`.
- **The operator only:** credentials and provider keys, `security.*` and other settings that bound agents (fence, Jev, providers, MCP servers). Everyone gets 403 `operator_only`: ask the user to do them in the app.

`rushdino <scope> --help` lists a scope's commands. Read `catalog describe` or the command's `--help` for its full current syntax and schema. Report completion from the command's completion signals, not status alone: Run admission and observation are not work completion (see below). If no listed command fits, say so; never claim a change you did not make.

The host (`machine.*`) is documented there and is not repeated below.

## Older CLI commands

Run these through the `bash` tool with `--json` where documented for machine-readable output. Run catalog operations belong to the section below, not this table.

| Need | How |
|---|---|
| Hand work to a teammate | Use the `message_agent` tool (`to`, `content`); via CLI: `rushdino agent assign <id> --message <text> [--model-tier fast\|balanced\|deep] --json` |
| List agents / capabilities / spaces | `rushdino agent list --json`, `rushdino capabilities --json`, `rushdino space list --json` |
| Run a dev server, watcher or long test in the background | `rushdino process start --name <n> -- <command>`, then `process wait <n> --for-output <regex>`, `process logs <n>`, `process stop <n>` |
| Generate an image | `rushdino image generate --prompt <text> --name <snake_case> --json` |
| Search memory or past conversations | `rushdino memory search <q>`, `rushdino session search <q>`; Dreaming learns the rest |
| Read / write / edit files | use `read`, `write`, `edit` tools |
| Web search / fetch | use `web_search`, `web_fetch` tools |

## Command Reference

### Sessions

```
rushdino session list [--json]
rushdino session get <id> [--json]
rushdino session search <query> [--json]
```

### Images

```
rushdino image generate --prompt <text> --name <snake_case> [--codex|--antigravity|--gemini] [--resolution 1K|2K|4K] [--aspect-ratio <w:h>] [--json]
```

Saves one PNG under the runtime home's `documents/images` and returns its `path` and `provider`. Without a backend flag it tries Codex, then Antigravity, then Gemini. Set the `bash` call's `timeoutSeconds` to 200 or more.

### Agents

For `agent assign`, Main selects `--model-tier` for the task: `fast` for routine work (the default), `balanced` for substantial work, or `deep` for unusually difficult reasoning or complex work.

```
rushdino agent list [--json]
rushdino agent get <id> [--json]
rushdino agent assign <id> --message <text> [--model-tier fast|balanced|deep] [--json]
rushdino agent handoff --from <from> --to <to> --message <text> [--json]
```

Use the `message_agent` tool for direct inter-bot messaging rather than shell commands.

### Background processes

A command that must keep running after the `bash` call (a dev server, a watcher, a long test run) goes to the server, never `&`, `nohup` or `disown` in `bash` (refused with a pointer here). It runs in your workspace under the same fence and risk check as your `bash`, and stops after 4 hours, when your conversation is reset or when the server stops.

```
rushdino process start [--dir <path>] [--name <name>] [--max-lifetime <secs>] [--json] -- <command…>
rushdino process list [--json]
rushdino process status <id|name> [--json]
rushdino process logs <id|name> [--tail N] [--since <cursor>] [--follow-for <secs>] [--grep <regex>] [--stream stdout|stderr] [--json]
rushdino process wait <id|name> [--for-output <regex>] [--timeout <secs>] [--since <cursor>] [--json]
rushdino process stop <id|name> [--json]
```

- `start` runs in `--dir` (default: the current directory); one word after `--` is run as a shell line (`-- 'cd web && npm run dev'`), several are quoted. It returns `{id, name, command, cwd, fenced, state, pid, startedAt, expiresAt, owner, cursor}`; `state` is `running`, `exited` (`exitCode`) or `killed` (`stopReason`: `stopped`, `lifetime`, `conversation_reset`, `server_shutdown`, `signal`). A name is unique among your running processes.
- `logs` returns `lines` (`{seq, stream, text}`), `next` (pass as `--since` to read on), `dropped` (asked-for lines the 2 MB / 20,000-line buffer already dropped) and `truncated` (more than one read's 500 lines or 64 KB after `next`). Without `--tail` or `--since` it returns the last 100 lines; `--follow-for` waits that long for new output first.
- `wait` returns `outcome`: `matched` (with `line`), `exited` or `timed_out`, plus the last 20 lines in `tail` when nothing matched; it exits 1 unless it matched (or, without `--for-output`, the process ended). It searches all kept output, so a line printed before the call still matches.
- `stop` sends SIGTERM to the process group and SIGKILL after 5 seconds. You see and stop only your own processes.

### Runs: discover, act, reconcile

- A Run is one agent execution. Discover `run.start|get|wait` through `rushdino catalog describe --command-id <scope.operation> --json`. Use the returned schema and help rather than guessing flags from older CLI commands.
- Supply arguments either as typed flags or as one `--args-json` object, never both. Resource IDs are `arguments.id` (`--id`), not positional IDs or envelope ids. Request identity is metadata supplied with `--request-id`, outside the argument object. These operations need no `--json`.
- Main starts a Run with `run.start`; other agents ask Main via `message_agent` (`to: "main"`). Keep the start request identity and payload before sending. `accepted` means durable admission, still pending. After `unknown`, retry the same identity and payload to reconcile admission, never start again with a new identity. A replay returns the original admission snapshot; observe its Run ID for current state.
- Run results live in `data.run` with `id`, `state`, `outcome` and `error`. Command `status: succeeded` means admission/observation completed, not that the Run succeeded. Only `outcome: success` supports reporting work success; `failure` and `aborted` are terminal but unsuccessful, and `pending` is unfinished.
- Use `rushdino run wait --id <run-id>` to wait for completion or intervention. The default `--until actionable` returns for terminal states or `awaiting_input`, `awaiting_approval` or `blocked`; handle intervention through the existing conversation/approval channel. Use `--until terminal` only when terminal state is needed. `--timeout-ms` accepts 0 through 60000 (default 25000). Deadline expiry returns `accepted` with the current snapshot, not completion or cancellation. After `unknown` (`data: null`), observe the same Run with get/wait again; a wait timeout or disconnect never aborts it.

For example, `rushdino run get --id <run-id>` reads current state; `rushdino run wait --args-json '{"id":"run_demo","until":"terminal","timeoutMs":25000}'` uses the object form. Run listing and abort remain older commands; discover their syntax separately with `--help`.

### Errors and approval

- For Run catalog operations, read the stdout envelope's status, data and error even on non-zero exit; exit code alone cannot establish work success or whether an unknown mutation happened. Older commands document their own stderr/exit behavior.
- An operator-only call exits 1 with `operator_only`; ask the user instead of retrying.
