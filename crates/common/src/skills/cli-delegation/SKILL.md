---
name: cli-delegation
description: Check installed local CLI capabilities (`rushdino capabilities --json`) before invoking external CLIs (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) via `bash` or `rushdino process start`.
metadata:
  category: coding
  tags: cli, delegation, codex, claude, agy, capabilities
allowed-tools: bash read
---

# CLI Delegation

Never assume an external CLI (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) is installed or signed in. Discover host capabilities first, respect the Layer A / Layer B boundary, and run only what is confirmed available.

## 1. Check capabilities first

Run `rushdino capabilities --json` in `bash` before delegating to or invoking any local CLI:

```bash
rushdino capabilities --json
```

Read `localClis` in the JSON output:
- Only invoke a CLI when its entry has `"available": true`.
- If a CLI reports `"available": false`, do not guess paths or invoke it anyway — complete the work with RushDino's own tools (`read`, `write`, `edit`, `glob`, `grep`, `bash`) or report the missing CLI clearly.
- Check `usageHint` and `capabilities` on each available entry for the intended invocation pattern.

## 2. Respect the Layer A vs Layer B boundary

- **Layer A (`providers`)** holds RushDino's own LLM provider connections (`subscription_oauth` or `api_key`) running in RushDino's provider transport.
- **Layer B (`localClis`)** holds standalone local CLI work tools running under their own CLI-managed authentication (`"authMode": "cli_only"`).
- Never read, copy, or extract credentials from a CLI's config directory, and never try to route RushDino's own model turns through a Layer B CLI.

## 3. Invoke `codex`, `claude`, or `agy` cleanly

### Short bounded tasks (`bash`)

Pass an explicit non-interactive prompt, working directory, and appropriate timeout:

- **Codex (`codex`)**: `codex exec --cd "<workspace>" "<prompt>"`
- **Claude Code (`claude`)**: `claude -p "<prompt>"` (inside the target workspace directory)
- **Antigravity (`agy`)**: run `agy` with explicit subcommand/arguments per `agy --help`, or use `rushdino image generate --antigravity ...` for image generation.

### Long-running tasks (`rushdino process start`)

For tasks that may run longer than a single `bash` timeout (or watchers/servers), never use `&`, `nohup`, or `disown` in `bash`. Start them via the server process manager:

```bash
rushdino process start --name cli-task --dir "<workspace>" -- codex exec "<prompt>"
rushdino process wait cli-task --timeout 120
rushdino process logs cli-task --tail 100
rushdino process stop cli-task
```

Check exit status and output before claiming success; if the external CLI fails on auth or missing sign-in, report the failure rather than attempting credential workarounds.
