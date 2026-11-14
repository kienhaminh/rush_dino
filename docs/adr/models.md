# Model selection

## Main chooses a tier for delegated work (ADR 0081)

- Main uses OpenAI `gpt-6.1-terra` by default. A usable OpenAI provider connection is required; a fresh home does not manufacture one, and the server remains healthy while waiting for a connection. A saved custom OpenAI profile is used explicitly and requires API-key authentication; if it cannot resolve, it fails rather than switching accounts. For official OpenAI profiles, the saved profile is tried first, then other usable official accounts.
- Main admits ordinary turns through a fallible default provider/model resolver and uses the engine-level agent settings, including thinking effort and compaction. Provider changes apply at admission for the next turn. Explicit per-request API overrides and pinned executions stay scoped to their requests.
- Provider kinds are OpenAI, Anthropic, OpenRouter, OpenCode and Vercel AI Gateway; each authenticates with an API key or a subscription sign-in. Ollama and keyless profiles were removed: a saved profile of a removed kind stops the load with a message naming the entry to delete, and is never rewritten.
- A provider profile is a connection, not a model: it carries no default model, and an older `config.toml` that had one keeps the model it ran.
- There is no model picker; the harness chooses the model. Chat and Settings do not offer one. Provider connections remain manageable in Settings. Automatic routing does not need TypeSafe or Jev.
- When Main delegates to a teammate, it selects `fast`, `balanced`, or `deep` for the task; an omitted tier means `fast`. The active provider resolves the tier. Other agents cannot select a delegation tier on Main's behalf.
- Asynchronous assignments persist the selected tier and originating provider profile with the assignment, so execution uses the same choice after queuing or restart. If that profile is unavailable, execution fails instead of switching providers. New assignments default to `fast` when no tier is supplied; older assignments with no recorded tier retain their historical behavior.
- Runs retain the actual provider and model in their records.
Why: Main can match team capability to the work without asking the operator to pick a model for each conversation or adding a separate routing call. Provider connection remains an explicit prerequisite for execution.

Historical records and explicitly pinned executions keep the meaning they had under the earlier chat picker and Jev routing.
