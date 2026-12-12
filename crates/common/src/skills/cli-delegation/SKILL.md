---
name: cli-delegation
description: Delegate bounded work to an installed coding agent CLI and verify its changes.
metadata:
  category: coding
  tags: cli, delegation, codex, claude, opencode, agy, capabilities
allowed-tools: capabilities bash read
---

# CLI Delegation

Delegate when a coding agent can usefully work independently or the user requests it. For a server CLI check `capabilities` first. In `local_clis`, `available` confirms installation only. Only use an available CLI. Each CLI handles its own sign-in. Never inspect or copy credentials.

For a CLI on the operator’s computer in a direct desktop chat, use `bash` with `target=client` and `command=capabilities`, then `command=codex exec <plain text task>` if available. Each request needs approval. Local Codex can use the RushDino MCP tools to inspect the attached server Space. Apply and test changes with server tools. If declined, respect the decision.

Give the CLI the goal, working directory, files it owns, constraints and how to verify success. Preserve others' work. Keep concurrent writers in separate worktrees. A delegation grants no extra authority to commit, publish or change permissions.

Use the CLI's `usage_hint` from the repository directory. Choose permissions appropriate to the task. For long runs use `bash` with `process.action=start` with an explicit `cwd` and check its logs and exit status. Resume by session ID when multiple runs share a host.

Check the actual diff, including new files, and run relevant project checks. If the CLI is unavailable or fails, inspect partial results before continuing with available tools. Report any unmet requirement, including a specifically requested CLI that could not run.
