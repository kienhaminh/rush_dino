# Model selection

## Main chooses a tier for delegated work (ADR 0081)

- Main uses OpenAI `gpt-6.1-terra` by default. A usable OpenAI provider connection is required; a fresh home does not manufacture one, and the server remains healthy while waiting for a connection. A saved custom OpenAI profile is used explicitly and requires API-key authentication; if it cannot resolve, it fails rather than switching accounts. For official OpenAI profiles, the saved profile is tried first, then other usable official accounts.
- Main and Telegram admit ordinary turns through the same fallible default provider/model resolver and use the same engine-level agent settings, including thinking effort and compaction. Provider changes apply at admission for the next turn on either surface; Telegram never silently switches back to the engine's older provider when the shared resolution fails. Explicit per-request API overrides and pinned executions stay scoped to their requests. Channel conversations retain independent history, context cursors and prompt Epochs; transport-specific delivery and Telegram group access rules remain channel boundaries.
- Chat and Settings do not offer a model picker. Provider connections remain manageable in Settings. Automatic routing does not need TypeSafe or Jev.
- When Main delegates to a teammate, it selects `fast`, `balanced`, or `deep` for the task; an omitted tier means `fast`. The active provider resolves the tier. Other agents cannot select a delegation tier on Main's behalf.
- Asynchronous assignments persist the selected tier and originating provider profile with the assignment, so execution uses the same choice after queuing or restart. If that profile is unavailable, execution fails instead of switching providers. New assignments default to `fast` when no tier is supplied; older assignments with no recorded tier retain their historical behavior.
- A Workflow script may select a `modelTier` for an `agent.run` task; the tier resolves on the Workflow's pinned provider. Omitting it keeps the pinned Workflow model, including for existing scripts. An unavailable pinned provider fails rather than silently switching.
- Runs retain the actual provider and model in their records. Experiments retain their explicit provider/model comparisons and historical records remain intact.

Why: Main can match team capability to the work without asking the operator to pick a model for each conversation or adding a separate routing call. Provider connection remains an explicit prerequisite for execution.

This supersedes the chat picker and Jev routing decisions in ADR 0019, 0020, 0021, 0025, 0032 and 0080. Those decisions do not change the meaning of historical records or explicitly pinned executions.
