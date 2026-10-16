# Background runs derive their model

Status: accepted

## Context

ADR 0020 gave unattended work its own `background_model` setting in Settings → Providers. An operator who had connected a provider and chatted with it still had to find that setting before a cron job, a Workflow, a Telegram message or a Project request would run, and Workflows waited until it was set. The operator already says which provider they want each time they pick one in the chat picker.

## Decision

- **The provider comes from the chat.** An unattended run (cron, the agent inbox and Project PM turns, Workflows, Telegram, background sessions) uses the profile of the last Main chat request that named one, read from `runtime_runs.fallback_profile_id` of the `desktop` conversation; no new storage. Only requests that name a profile set it: a chat request without one, Telegram and background runs record none. When there is none, or it no longer resolves (deleted, signed out, no key), the first profile that resolves is used.
- **Derived per run.** Each run resolves it when it starts, so changing the chat picker does not rebuild the engine. Knowledge-graph extraction and learning reviews use the provider resolved the same way when the engine was built. A Workflow pins the profile and model when it is created; a pinned profile that no longer resolves fails the node with `pinned_provider_unavailable`.
- **Jev picks the model within it.** An Agent's pinned model or Model tier wins; otherwise Jev picks the tier and effort from the run's input, as ADR 0019 does for a chat turn in `auto`, whatever `agent.model_selection` says. Without a TypeSafe key, or when Jev fails or times out, the run uses the profile's seed model. Answers are kept in memory by input text, so a cron job or Workflow node that repeats its prompt asks Jev once per server start.
- **No background setting.** `background_model` is removed from `config.toml` (an old key is ignored), from Settings, from `/healthz` (`background_ready`) and from the doctor findings. Background work is ready when chat is.
- **Promotions set the profile's default model.** A winning Variant whose model differs promotes to the default model of the Variant's profile, the model every fallback in this ADR uses.

## Consequences

- An operator who never opens Settings gets background work on the provider they chat with.
- Background work can change provider when the operator picks another one in the chat, without a separate confirmation.
- The first run of a new prompt waits up to two seconds for Jev, like a chat turn in `auto`.
- `background_model_choice` in `crates/server/tests/it` covers cron, Telegram and a Workflow on a home where no background model was ever set, and the fallback after the picked profile is deleted; it writes `background_model_choice.json`.

## Amendment (ADR 0032)

Unattended runs now use Main chat's picked profile and model first, and ask Jev only when the effective model selection is `auto` ([ADR 0032](0032-runs-default-to-the-main-chat-model.md)).
