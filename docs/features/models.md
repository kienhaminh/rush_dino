---
title: "Models"
description: "Which provider and model a run uses, and who chooses."
---

<Info>**Status:** Built.</Info>

## OpenAI defaults

RushDino offers three ChatGPT models, in this order.

1. GPT-6.3 Astra (`gpt-6.3-astra`), the default for new connections.
2. GPT-6.2 Astra (`gpt-6.2-astra`).
3. GPT-6.2 Sol (`gpt-6.2-sol`).

OpenAI subscription discovery and Codex CLI only consider these models, even when the account advertises another default. The bundled list does not verify account access. The CLI picker shows the supported models discovered on that account and uses the bundled list for display if discovery returns no usable entries. Other providers keep their own catalogs.

- The catalog lists a 1,050,000-token window. RushDino applies its [context budget](context.md#context-budget), 272,000 tokens by default.
- The catalog supports `low`, `medium`, `high`, `xhigh` and `max`. The [desktop picker](desktop-app.md) offers the first three and preserves an existing higher setting.
- The Codex Responses request keeps tools, streaming, cache keys and the bot’s instructions. It omits Pro and Ultrafast modes. The shared prompt contains no model-specific style template.
- Cost estimates use the standard short-context rates and the 30-minute cache write rate. They do not measure a subscription’s remaining quota or account for long-context or fast-mode pricing.

See the [OpenAI migration guide](https://developers.openai.com/api/docs/guides/latest-model#migration-quickstart) and [model reference](https://developers.openai.com/api/docs/models/gpt-6.3-astra).

## Rules

### Teammate model tiers

- **The tier is a setting, never a per-message choice.** A bot's tier (`fast`, `balanced` or `deep`) is set in its settings when it is created or edited, and a recurring loop's in the loop's settings. Messages, assignments, Board tasks and Space file chats carry no tier; the receiving bot runs on its own setting. A bot or loop with no tier runs in normal mode: its own model, or the harness default; nothing falls back to `fast`. The active provider resolves the tier to a model. OpenAI resolves every tier (`fast`, `balanced`, `deep`) to the active curated model, defaulting to `gpt-6.3-astra`, and Anthropic resolves every tier to `claude-opus-5-5` (never downgrading to Haiku or Sonnet).
- **A queued message keeps its provider.** An asynchronous message or assignment stores the provider profile it came from, so it runs on the same connection after queuing or a restart. If that profile is unavailable the turn fails; it does not switch providers.
- **New bots inherit their model at run time.** Creating a bot without a model or capability tier leaves both fields empty. A saved model or tier remains a preference on later runs.
- **Dreaming resolves the available default once per run.** With an assigned account, the bot keeps that connection and prefers its selected model if listed. With an inherited connection, Dreaming checks the selected subscription first and can use another ready subscription. Codex, Claude Code and Antigravity report model choices over their local CLIs. With direct OAuth, RushDino requests the signed-in account’s model list. With no available preference, OpenAI and Codex try GPT-6.3 Astra when listed. Otherwise the advertised default or first listed model wins. If the account cannot supply a list, its work waits. Model listings can be cached and providers enforce inference permissions and quota on each call.
- **A run records the provider and model it actually used.**

Why: a bot's capability and cost are the operator's choice, made once in its settings; letting each sender pick a tier per message would spread cost decisions across the team with no one accountable for them.

### Provider connections

- **Visual tool results.** Native OpenAI subscription Responses and Anthropic transports accept temporary images attached to matching tool results. Other transports keep text-only results. Image inspection tools are withheld on background and channel turns. Browser access rules still apply. Image data is sent to the active provider when inspected and is omitted from saved conversation history.
- **Main uses the saved model when available.** Automatic selection follows the account rules above. A run can still select an exact model. If every subscription catalog is offline or unsupported, valid direct sign-in credentials can still start the foreground engine using its saved or bundled model. Dreaming rechecks availability on its next pass. Gateway profiles require an explicit model. A fresh home waits for its first connection.
- **A profile is a connection, not a model.** It carries no default model. Provider kinds are OpenAI, Anthropic, Antigravity, OpenRouter, OpenCode and Vercel AI Gateway; there are no keyless profiles. OpenAI and Anthropic connect only by subscription sign-in or a ready local CLI, never by API key; Antigravity connects only through its local CLI; OpenRouter and Vercel connect with an API key; OpenCode connects with an API key or its local CLI. A saved OpenAI or Anthropic API-key profile still loads, but resolving it fails with a message to sign in instead; old top-level OpenAI and Anthropic keys in `credentials.toml` are ignored and dropped on the next save. A subscription sign-in token goes only to that provider's official host over HTTPS (`api.anthropic.com` for Anthropic; `chatgpt.com` or `api.openai.com` for OpenAI): a sign-in profile whose saved base URL names any other host, another scheme or port, or credentials in the URL is refused when saved and fails when used, so a custom proxy is not supported. Settings › Providers offers the model API keys for OpenRouter and Vercel; each model key is saved on that provider's profile, creating one when none exists. A saved profile of an unsupported kind stops the load with a message naming the entry to delete and is never rewritten.
- **Automatic selection follows the connection.** The selected subscription has priority. If it is unavailable, an inherited route can use another signed-in OpenAI or Anthropic account. When the remote listener is enabled, automatic selection and quota discovery use server OAuth profiles. A CLI explicitly selected by the operator can still run on its own host. A local-only server can also discover a ready subscription CLI. Explicit foreground model selections and assignments queued for a particular account retain their existing constraints.
- **One subscription shows once.** A sign-in profile that was never signed in, while another profile of the same provider is, is a leftover (for example one carried over from another machine), not a second account. The profile list, Settings › Providers, Usage and the model picker leave it out, and a new ChatGPT or Claude sign-in goes to the signed-in profile, never to the leftover.
- **Each bot carries its own model and effort setting.** Per-bot `profile_id`, `model`, and `effort` are stored on each bot row in SQLite and configured inline in the right-hand bot panel on `/chat` (or via CLI). Operators may set a preferred model, effort or tier when creating or editing a bot. A bot with an empty model field inherits its working model at run time. Explicit per-turn API overrides still take precedence when supplied. Assignments (`POST /api/agents/:id/assign`) and messages honor the target bot's configured `profile_id`/`model`/`model_tier`/`effort`, and a bot with none of these runs on the harness default; setting `bot.model` without `profile_id` resolves on the active profile when no originating Main turn model is attached; and `wake_main_from_inbox` preserves an explicitly configured `main.effort`.
- **A running turn keeps the choice it started with.** Changing a bot's model or effort in the right-hand panel is disabled during an active turn (and steering does not replace it mid-run).
- **Settings › Providers discovers local provider CLIs automatically.** Settings › Providers probes the local provider CLIs (`codex`, `claude`, `agy`, `opencode`) across `PATH`, standard install directories, and `[local_clis].bin_dirs` via each CLI's official status and model commands rather than requiring manual profile creation in Settings.
- **Subscription quota is read through official CLI interfaces.** Quota for detected local CLIs (`codex`, `claude`, `agy`) is collected through each CLI's own interface (`codex app-server`, `claude` control channel, `agy usage --json`) and cached in `subscription_quota_cache`, without copying CLI tokens or calling unofficial endpoints.
- **ChatGPT sign-in and chat readiness are separate.** The server discovers models from the ChatGPT Codex catalog for the signed-in account. After sign-in, Settings refreshes chat health and shows a pending usage reading until the first quota sample or an error arrives. The desktop checks for that sample for up to 80 seconds while Providers stays open.
- **An old quota reading never passes for current.** The server refreshes quota every minute. A cached reading whose last refresh failed, including a sign-in that expired and cannot be renewed, or one older than ten minutes, is reported `stale` (Settings shows **Out of date**) with the failure's reason, never as a fresh reading.
- **Direct HTTP and headless CLI execution are split by provider surface.** API-key profiles (`OpenRouter`, `Vercel`, `OpenCode`) and saved `OpenAI` OAuth profiles execute over direct HTTP, keeping RushDino's in-process ReAct loop. Ready auto-detected local CLIs are exposed as virtual connections (`cli:claude`, `cli:antigravity`, `cli:codex`, `cli:opencode`) without writing credentials to `config.toml` or `credentials.toml` (`cli:codex` is omitted when a saved OpenAI OAuth profile already exists, and `cli:claude` when a saved Anthropic OAuth profile does, so one subscription is offered once), and execute via each CLI's official headless mode (`claude -p` with `--system-prompt-file`, `agy -p --output-format stream-json`, `codex exec --json`, `opencode run --format json`). Headless CLI turns receive RushDino's registered tools through an ephemeral per-turn loopback MCP bridge on `127.0.0.1` authenticated with a per-turn bearer token while each CLI's own built-in tools stay off or sandboxed to the turn's workspace by flags RushDino sets on every call ([Safety](safety.md#runtime-guardrails)).
- **Model keys and tool keys live apart.** Settings › Providers saves the **OpenRouter** and **Vercel** model API keys, creating a profile for that provider when none exists; its **Services** group saves the tool keys, named for what they do (Image generation for `Gemini`, Web search for `TinyFish`, Memory review for `TypeSafe`). Settings › Connectors and MCP servers hold the MCP servers.
- **Headless group actions.** When the per-turn RushDino loopback bridge offers `group_chat`, the Codex process delegates approval for that tool to the runtime. Group scope, membership, leadership, and board checks still apply. This override lasts for the individual CLI invocation and leaves the approval behavior of other tools unchanged.
- **Local CLI token isolation stays enforced.** Installed coding agent CLIs (`codex`, `claude`, `agy`, `opencode`) expose availability and capability metadata via `GET /api/system/capabilities` and `GET /api/providers/clis`: RushDino never extracts or copies CLI OAuth tokens.
- **A running provider pins its connection, not a token.** Credentials are reloaded for each request, and disconnecting fails the next call with no API-key fallback. A credential rotation, once started, finishes and is saved even if the caller that triggered it is cancelled.
- **Anthropic history keeps the provider's own blocks.** Assistant history retains the ordered native response blocks, signed and redacted thinking included, through tool rounds and reload. Only Anthropic is sent them back, and display feeds omit them.
- **Model selection happens before a turn begins.** A running turn keeps its resolved model and effort through completion.

Explicit account assignments keep their cost and data on the chosen connection. A bot that inherits its connection can use a ready, signed-in subscription.


## Code

| Path | Holds |
| --- | --- |
| `crates/providers/src` | Provider transports, the `TokenProvider` boundary, model catalog and tiers |
| `crates/providers/src/cli_headless/` | Headless CLI provider transports (`claude`, `agy`, `codex`, `opencode`) |
| `crates/agent/src/mcp_bridge.rs` | Ephemeral per-turn loopback MCP tool bridge for headless CLI turns |
| `crates/auth/src` | Subscription sign-in, token refresh, and `CachedTokenSource` |
| `crates/server/src/provider_profiles/` | Provider profile resolution, OAuth sign-in completion, and catalog loading |
| `crates/server/src/cli_providers.rs` | Automatic local CLI provider discovery, auth probing, and CLI subscription quota parsing |
| `crates/server/src/provider_runtime/` | Resolving the provider for a run |
| `crates/server/src/routes/system.rs` | System status, health, prompt, tools, and Layer A/B capabilities routes |
| `crates/server/src/run_overrides.rs` | The model choice of a chat turn |
| `crates/agent/src/model_choice.rs` | The model a run is bound to |
| `crates/providers/src/tier.rs` | Model tiers |
| `crates/desktop/src/views/chat/model_picker.rs` | Right-hand Bot Info panel model and effort controls |
| `crates/desktop/src/views/settings` | Settings: Providers, Connectors, Usage, Server and App |
