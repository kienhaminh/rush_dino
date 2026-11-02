# Model selection

The model the operator picks in Main chat is the default for every run that names no model, chat and unattended work alike, and it is saved on the server so all clients share it. In `auto` mode Jev picks the model tier and reasoning effort of each run within that provider, with Main chat's pick as the fallback; `auto` only takes effect with Jev enabled and a TypeSafe key (ADR 0044). Explicit per-run choices and an Agent's pinned model or tier win, and a Workflow always keeps the provider it pinned; in `auto`, Jev never picks above the run's model for unattended runs or above a Workflow's pinned model.

## Each run carries its own model (ADR 0020, ADR 0025)

- Every chat request carries its provider profile and model explicitly. The actual model is recorded with the run, and concurrent runs on different providers stay independent.
- Changing the picker never changes a provider's seed model.
- Main chat's picker choice is one shared preference stored in server configuration: a configured profile and an optional model override. No override means "follow that profile's current default model". Removing the profile clears the choice.
- Web and desktop load the preference at startup, follow changes made by other clients, and save deliberate picker changes immediately; a send waits until the save is confirmed. A failed save is shown to the user and restores the last confirmed selection. A client whose saved profile cannot be found falls back to an available one.
- Picking a model in a picker also switches the mode to `manual`.
- Manual chat effort choices come from explicit provider/model capability metadata, not the `is_reasoning` flag. Unknown effort ranges offer the provider default. Known models reject unsupported explicit effort at run admission; changing models clears the web's per-model effort choice. `max` is a wire effort; Codex's `ultra` orchestration mode is not.
- The bundled OpenAI/Anthropic catalog is maintained from the [OpenAI model guide](https://developers.openai.com/api/docs/guides/latest-model) and [Claude model overview](https://platform.claude.com/docs/en/models/overview), with effort ranges from their model pages and [Claude effort reference](https://platform.claude.com/docs/en/build-with-claude/effort). The November 2026 refresh adds GPT-6.1 Sol/Terra and Claude Sonnet/Haiku 5.5. Live gateway catalogs retain their existing refresh/fallback behavior.
- Synchronous delegates inherit the run's provider.
- A fresh home has no synthetic provider profile. The server reports healthy while it waits for a provider connection, and the app asks the user to connect one.

Why: explicit run metadata keeps concurrent provider choices independent and records the real model in traces. Browser or process-local state lost or isolated the choice across clients and restarts, and shared server configuration already owns persistent operator settings.

## Runs that name no model use Main chat's pick (ADR 0032, ADR 0021, ADR 0025)

- A run that names no model (Telegram, cron, the agent inbox, Project-scoped Main and teammate turns, Workflows, background sessions, a plain chat API call) uses Main chat's pick: its profile when the run names no profile either, and its model when the run's profile is that profile. Per-run overrides still win.
- When the pick does not resolve (deleted, signed out, no key), the run uses the profile of the last Main chat request that named one, then the first profile that resolves. Only Main chat requests that name a profile count; Telegram and background runs never set it.
- The choice is resolved when each run starts, so a new pick takes effect on the next run without rebuilding the engine or restarting. Knowledge-graph extraction resolves its provider the same way, once, when the engine is built.
- There is no separate background model setting; an old background-model config key is ignored. Background work is ready when chat is, and it follows the provider the operator chats with, including when the operator switches providers, without a separate confirmation.
- A Workflow pins its profile and model when it is created. Its pinned provider always holds: if the profile no longer resolves, the node fails rather than switching provider. Its pinned model holds in `manual`; in `auto`, Jev picks per node at or below that model.
- An Agent's pinned model or Model tier wins, but never ranks above the profile's default model.

Why: operators had to find a separate background setting before cron, Workflows, Telegram or Projects would run, while they already say which model they want every time they pick one in Main chat. Running unattended work on the profile's seed model instead of the visible pick surprised them.

## Jev picks the tier and effort in auto mode (ADR 0019, ADR 0021, ADR 0032)

- Model selection is `manual` (the default) or `auto`. Runs use the effective selection: `auto` only when Jev is enabled and a TypeSafe key is set, otherwise `manual`; choosing `auto` enables Jev. Auto is offered only after a key is saved; Settings and `rushdino configure` ask for it, choosing `auto` without one is refused, and the app and CLI say which mode is in effect and why.
- In `auto`, Jev answers two choice questions about the run's input: the tier (`fast`, `balanced`, `deep`) and the reasoning effort (`low`, `medium`, `high`). The tier resolves to a model of the run's profile, so it never crosses providers and a local profile keeps its one model. The effort applies to that run only. The web chat sends no model in `auto`, so Jev routes its messages.
- The same applies to unattended runs: in `auto` Jev picks their tier and effort, never above the run's model (for a Workflow node, never above its pinned model); in `manual` they keep Main chat's model and Jev is not asked. Main chat turns in `auto` are not capped.
- Anything other than a valid answer (an error, no answer within the short timeout, a missing or out-of-list value) uses Main chat's model with the run's requested or configured effort. Nothing is guessed.
- Only the input text, cut to a fixed length, leaves the machine: no tools, files or history.
- Each `auto` run waits up to two seconds for Jev. Answers are memoized by input text, so a repeated cron or Workflow prompt does not ask Jev every time.
- Jev never overrides an Agent's pinned model or tier.

Why: making the operator choose a model and effort for every message runs a greeting and a design task at the same depth, and Jev already judges short texts cheaply. A stored `auto` that silently did nothing without a key was misleading, so the key gates it; and `manual` has to mean no routing anywhere, or unattended runs drift from the model the operator sees selected.
