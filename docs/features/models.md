---
title: "Models"
description: "Which provider and model a run uses, and who chooses."
---

<Info>**Status:** Built.</Info>

## Rules

### Teammate model tiers

- **The tier is a setting, never a per-message choice.** A bot's tier (`fast`, `balanced` or `deep`) is set in its settings when it is created or edited, and a recurring loop's in the loop's settings. Messages, assignments, Board tasks and Space dispatches carry no tier; the receiving bot runs on its own setting. A bot or loop with no tier runs in normal mode: its own model, or the harness default; nothing falls back to `fast`. The active provider resolves the tier to a model. OpenAI resolves every tier (`fast`, `balanced`, `deep`) at or above `gpt-6.2-sol` (never downgrading to smaller models like `luna` or `terra`), and Anthropic resolves every tier to `claude-opus-5-5` (never downgrading to Haiku or Sonnet).
- **A queued message keeps its provider.** An asynchronous message or assignment stores the provider profile it came from, so it runs on the same connection after queuing or a restart. If that profile is unavailable the turn fails; it does not switch providers.
- **Unattended runs use the bot's settings,** or the harness default when the bot names no model or tier. A new bot created without an explicit `model` or `model_tier` gets a model chosen for it at creation and saved on the bot: the connected provider's default (`claude-opus-5-5` when Claude is connected, `gpt-6.2-sol` when OpenAI is).
- **A run records the provider and model it actually used.**

Why: a bot's capability and cost are the operator's choice, made once in its settings; letting each sender pick a tier per message would spread cost decisions across the team with no one accountable for them.

### Provider connections

- **A connection is a prerequisite, not something RushDino invents.** Main uses one harness default model (`gpt-6.2-sol` on OpenAI and `claude-opus-5-5` on Anthropic; other providers such as OpenRouter, OpenCode, and Vercel still require an explicit model). A fresh home has no connection and manufactures none; the server stays healthy while it waits for one.
- **A profile is a connection, not a model.** It carries no default model. Provider kinds are OpenAI, Anthropic, OpenRouter, OpenCode and Vercel AI Gateway; there are no keyless profiles. OpenAI and Anthropic connect only by subscription sign-in, never by API key; the others connect with an API key. A saved OpenAI or Anthropic API-key profile still loads, but resolving it fails with a message to sign in instead; old top-level OpenAI and Anthropic keys in `credentials.toml` are ignored and dropped on the next save. A legacy `openai` or `anthropic` profile id still resolves, to the first signed-in account of that kind. A subscription sign-in token goes only to that provider's official host over HTTPS (`api.anthropic.com` for Anthropic; `chatgpt.com` or `api.openai.com` for OpenAI): a sign-in profile whose saved base URL names any other host, another scheme or port, or credentials in the URL is refused when saved and fails when used, so a custom proxy is not supported. Settings › Providers lists the model API keys for OpenRouter and Vercel beside the tool keys; each model key is saved on that provider's profile, creating one when none exists. A saved profile of an unsupported kind stops the load with a message naming the entry to delete and is never rewritten.
- **The only fallback is the documented one.** Resolving the default tries the saved official OpenAI profile first, then the operator's other usable official accounts. A custom profile, an explicit choice and a pinned execution fail when they cannot resolve; none switches account, provider or model.
- **Each bot carries its own model and effort setting.** Per-bot `profile_id`, `model`, and `effort` are stored on each bot row in SQLite and configured inline in the right-hand bot panel on `/chat` (or via CLI). A bot's model, effort and tier are decided when it is created or edited, never per turn or per message. There is no Auto choice: the picker always shows the bot's saved model. Explicit per-turn API overrides still take precedence when supplied. Assignments (`POST /api/agents/:id/assign`) and messages honor the target bot's configured `profile_id`/`model`/`model_tier`/`effort`, and a bot with none of these runs on the harness default; setting `bot.model` without `profile_id` resolves on the active profile when no originating Main turn model is attached; and `wake_main_from_inbox` preserves an explicitly configured `main.effort`.
- **A running turn keeps the choice it started with.** Changing a bot's model or effort in the right-hand panel is disabled during an active turn (and steering does not replace it mid-run).
- **Settings manages connections, not a second model picker.** The first connection added to a home with no saved preference becomes the default connection for new bots; later additions do not replace it.
- **The OpenAI and Anthropic catalogs are curated.** OpenAI lists only `gpt-6.2-sol` and `gpt-6.2-astra`; Anthropic lists only `claude-opus-5-5`. A model outside the list cannot be chosen for these providers.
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
| `crates/server/src/provider_profiles.rs` | Provider profile resolution, OAuth sign-in completion, and catalog loading |
| `crates/server/src/provider_runtime/` | Resolving the provider for a run |
| `crates/server/src/routes/capabilities.rs` | Read-only Layer A provider connection and Layer B local CLI capabilities summary |
| `crates/server/src/run_overrides.rs` | The model choice of a chat turn |
| `crates/agent/src/model_choice.rs` | The model a run is bound to |
| `crates/providers/src/tier.rs` | Model tiers |
| `crates/desktop/src/views/chat/model_picker.rs` | Right-hand Bot Info panel model and effort controls |
| `crates/desktop/src/views/settings` | Settings, including provider connections, General and Security |
