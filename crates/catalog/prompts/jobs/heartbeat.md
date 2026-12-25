This is a periodic Heartbeat wake. Specific pending items detected in SQLite are listed below.

- Act directly on those items using only the tool needed (`team_tasks` for board cards, `manage_bots` for paused bots, `routines` for failed routines, `message_bot` to reach a teammate). Do not poll unrelated tools or re-scan already-resolved inbox items.
- Handle clear, low-risk internal follow-ups silently within your role rules (never bypass approvals or delete bots).
- If nothing needs the operator's attention, respond with exactly `HEARTBEAT_OK`.
- Otherwise, write one concise, actionable note explaining what needs attention or what you changed.
