---
title: "Models"
description: "Which provider and model a run uses, and who chooses."
---

<Info>**Status:** Built.</Info>

## Rules

### Teammate model tiers

- **The sender picks the tier.** When Main or a peer bot messages a teammate via `message_agent` or `agent assign` it may select `fast`, `balanced` or `deep` for the task; an omitted tier means `fast`. The active provider resolves the tier to a model. OpenAI resolves every tier (`fast`, `balanced`, `deep`) at or above `gpt-6.2-sol` (never downgrading to smaller models like `luna` or `terra`), and Anthropic resolves every tier to `claude-opus-5-5` (never downgrading to Haiku or Sonnet).
- **A queued message keeps its choice.** An asynchronous message or assignment stores its tier and the provider profile it came from, so it runs with the same choice after queuing or a restart. If that profile is unavailable the turn fails; it does not switch providers.
- **Unattended runs use the harness default** unless their agent or assignment names a model or tier. Newly created peer bots default to `model = "gpt-6.2-sol"` when no explicit `model` or `model_tier` is passed (and map that default safely to `claude-opus-5-5` when executed on an Anthropic provider).
- **A run records the provider and model it actually used.**

Why: the bot that hands off the work knows it best, so it can match the teammate's capability to the task without asking the operator to pick a model for each message and without a separate routing call. Every tier resolves at or above the harness default, so a sender's choice cannot downgrade quality below it.

### Provider connections

- **A connection is a prerequisite, not something RushDino invents.** Main uses one harness default model (`gpt-6.2-sol` on OpenAI and `claude-opus-5-5` on Anthropic; other providers such as OpenRouter, OpenCode, and Vercel still require an explicit model). A fresh home has no connection and manufactures none; the server stays healthy while it waits for one.
- **A profile is a connection, not a model.** It carries no default model. Provider kinds are OpenAI, Anthropic, OpenRouter, OpenCode and Vercel AI Gateway, each authenticated with an API key or a subscription sign-in; there are no keyless profiles. A saved profile of an unsupported kind stops the load with a message naming the entry to delete and is never rewritten.
- **The only fallback is the documented one.** Resolving the default tries the saved official OpenAI profile first, then the operator's other usable official accounts. A custom profile, an explicit choice and a pinned execution fail when they cannot resolve; none switches account, provider or model.
- **Each bot carries its own model and effort setting.** Per-bot `profile_id`, `model`, and `effort` are stored on each bot row in SQLite and configured inline in the right-hand bot panel on `/chat` (or via CLI); A bot's model and effort are decided when it is created or edited, never per turn; `Auto` (omitted model) uses the harness default. Explicit per-turn API overrides still take precedence when supplied. Direct operator assignments (`POST /api/agents/:id/assign`) without an explicit `model_tier` honor the target bot's configured `profile_id`/`model`/`effort` before falling back to `fast`; setting `bot.model` without `profile_id` resolves on the active profile when no originating Main turn model is attached; and `wake_main_from_inbox` preserves an explicitly configured `main.effort`.
- **A running turn keeps the choice it started with.** Changing a bot's model or effort in the right-hand panel is disabled during an active turn (and steering does not replace it mid-run).
- **Settings manages connections, not a second model picker.** The first OpenAI connection added to a home with no saved preference becomes Auto's connection; later additions do not replace it.
- **Refreshing the model catalog only widens explicit choices.** It changes no default, tier or pinned model. A listed model is not proof of account access.
- **Claude subscription sign-in runs in RushDino's own provider transport and agent loop,** not in a separate agent worker. This is protocol compatibility, not a promise of subscription eligibility, billing or model access: a refusal for extra usage is an error, never permission to change instructions, accounts or payment settings.
- **Layer A provider connections are separate from Layer B local CLI work tools.** Configured provider profiles (Layer A, using `subscription_oauth` or `api_key` auth modes) run inside RushDino's provider transport. Installed local CLIs (`codex`, `claude`, `agy`, `opencode`, `gh`, `git`, `ffmpeg`) are Layer B work tools with a `cli_only` auth boundary: RushDino reports their availability and capability metadata via `GET /api/system/capabilities` without inspecting CLI credentials, copying tokens, or routing Layer A model inference through Layer B CLIs.
- **A running provider pins its connection, not a token.** Credentials are reloaded for each request, and disconnecting fails the next call with no API-key fallback. A credential rotation, once started, finishes and is saved even if the caller that triggered it is cancelled.
- **Anthropic history keeps the provider's own blocks.** Assistant history retains the ordered native response blocks, signed and redacted thinking included, through tool rounds, approval checkpoints and reload. Only Anthropic is sent them back, and display feeds omit them.
- **Nothing routes models per turn.** A run uses its bot's configured model and effort, an explicit per-turn choice, or a teammate tier; no automatic step picks a different model or effort.

Why: an account, its cost and its terms are the operator's choices. A silent switch to another account or provider would spend money and send data somewhere the operator did not pick, so anything not resolvable as chosen fails visibly.


## Code

| Path | Holds |
| --- | --- |
| `crates/providers/src` | Provider transports, the model catalog and tiers |
| `crates/auth/src` | Subscription sign-in and token refresh |
| `crates/server/src/provider_connections.rs` | The recorded connection test of each provider profile |
| `crates/server/src/provider_runtime.rs` | Resolving the provider for a run |
| `crates/server/src/routes/capabilities.rs` | Read-only Layer A provider connection and Layer B local CLI capabilities summary |
| `crates/server/src/run_overrides.rs` | The model choice of a chat turn |
| `crates/agent/src/model_choice.rs` | The model a run is bound to |
| `crates/providers/src/tier.rs` | Model tiers |
| `web/src/features/chat/BotModelSettings.tsx` | Right-hand Bot Info panel model and effort controls |
| `web/src/features/settings` | Settings, including connections |
