---
name: cli-delegation
description: Delegate bounded work to a client coding agent CLI and verify its changes.
metadata:
  category: coding
  tags: cli, delegation, codex, capabilities
allowed-tools: bash read
---

# CLI Delegation

For coding CLI work in a direct desktop chat, use `bash` with `target=client` and `command=capabilities`, then `command=codex exec <plain text task>` if available. Each request needs operator approval. Never inspect or copy credentials.

Client Codex can access only the linked client folder; it cannot access the server Space through RushDino MCP tools. Work on server Spaces directly with server tools. Give Codex a bounded goal, relevant files, constraints and verification instructions. Preserve others' work. Delegation grants no extra authority to commit, publish or change permissions.

If the client CLI is unavailable, declined or fails, do not retry the coding CLI on the server or another host. Report the outcome and any unmet requirement. Check the actual changes and run relevant checks when accessible.
