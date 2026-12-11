---
name: cli-delegation
description: Check installed local CLI capabilities (`capabilities` tool) before handing coding work to a coding agent CLI (`codex`, `claude`, `opencode`, `agy`), then run it non-interactively with explicit permissions and check its changes.
metadata:
  category: coding
  tags: cli, delegation, codex, claude, opencode, agy, capabilities
allowed-tools: capabilities background_process bash read
---

# CLI Delegation

Never assume a coding agent CLI (`codex`, `claude`, `opencode`, `agy`) is installed or signed in. Check first, run the CLI so it can work without a person to approve each step, and check what it changed before you report.

## 1. Check capabilities first

Call the `capabilities` tool before delegating to a coding agent CLI. It lists only coding agents; for any other tool, check with `command -v <tool>` in `bash`.

Read `localClis` in the JSON output:
- Only invoke a CLI when its entry has `"available": true`.
- If a CLI reports `"available": false`, do not guess paths or invoke it anyway. Do the work with RushDino's own tools (`read`, `write`, `edit`, `glob`, `grep`, `bash`) or report the missing CLI clearly.
- A CLI signs in on its own (`"authMode": "cli_only"`): never read or copy its credentials, and never route RushDino's own model turns through it.

## 2. Write a brief the CLI can finish alone

The CLI sees only your prompt and the folder. Say the goal, the files or area involved, the constraints (style, what not to touch), how to check the result (the test or build command), and whether it may commit. Unless the request calls for it, tell it not to commit, push, or run `git reset --hard`, `git clean` or `git stash`. Run one writing CLI per folder at a time; give parallel tasks in one repository their own worktree (`git-worktrees` skill).

## 3. Run it non-interactively

Nobody answers a CLI's approval prompts, so each recipe below grants its permissions up front. Run every recipe from the repository folder (the `cwd` of `bash` or `background_process`).

- **Codex (`codex`)**: `codex exec --cd "<repo>" --sandbox <mode> -c approval_policy="never" "<prompt>"`
  - `<mode>`: on macOS (`uname -s` prints `Darwin`), `danger-full-access`: RushDino's shell guard already fences the command, and Codex's own sandbox cannot start inside it (`sandbox_apply: Operation not permitted`). Elsewhere, `workspace-write`; if Codex reports its sandbox could not start, run it again with `danger-full-access`.
  - Add `--skip-git-repo-check` outside a git repository, and `--output-last-message "<file>"` to save its final answer to a file you can `read`.
  - Follow up in the same session: `codex exec --cd "<repo>" --sandbox <mode> -c approval_policy="never" resume --last "<follow-up>"` (`--last` is the newest Codex session; pass the session id Codex printed instead when another Codex run may have started since).
- **Claude Code (`claude`)**: `claude -p "<prompt>" --permission-mode acceptEdits --allowedTools "Bash,Read,Edit,Write,Glob,Grep" --output-format json`
  - In `-p` mode, Claude Code refuses any tool call that would need approval, so without these flags it cannot edit files or run commands.
  - The JSON has `result` (its final answer) and `session_id`. Follow up with `claude -p "<follow-up>" --resume "<session_id>"` and the same permission flags.
- **OpenCode (`opencode`)**: `opencode run --auto "<prompt>"` (`--auto` approves what its permission rules do not deny). Follow up with `opencode run --auto --continue "<follow-up>"`, or `--session <id>` for a given session.
- **Antigravity (`agy`)**: `agy -p "<prompt>"`, with other options per `agy --help`, or the `generate_image` tool (`provider: "antigravity"`) for images.

### Length of the run

A coding task usually takes minutes. In `bash`, pass `timeout_seconds` (up to 3600) for a run you will wait on; run anything longer with `background_process` (`start` with `cwd: "<repo>"`, then `wait` and `logs`).

## 4. Check its work before you report

- Check the exit status and the CLI's final answer. If it failed on auth or sign-in, report that rather than trying credential workarounds.
- Run `git status --short` and `git diff --stat`, then read the changes yourself: the CLI's summary is a claim, not proof.
- Run the repository's own checks (its instructions say which) and report what passed and what did not.
