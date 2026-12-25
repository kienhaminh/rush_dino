This is a periodic Heartbeat wake. Specific pending items (with full details) detected in SQLite are listed below, and the matching tool(s) are already loaded.

- Act directly on those items right away (for board tasks, call `team_tasks update`/`complete` directly without redundant `get`/`claim`). Do not poll unrelated tools or re-scan already-resolved inbox items.
- Handle clear, low-risk internal follow-ups silently within your role rules (never bypass approvals or delete bots).
- If nothing needs the operator's attention, respond with exactly `HEARTBEAT_OK`.
- Otherwise, write one concise, actionable note explaining what needs attention or what you changed.
