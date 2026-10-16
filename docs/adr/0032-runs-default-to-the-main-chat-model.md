# Runs that name no model use Main chat's pick; auto needs a TypeSafe key

Status: accepted. Amends ADR 0019, ADR 0021 and ADR 0025.

## Context

Model selection had two modes, `auto` (Jev picks the tier and effort of each message) and `manual`. A run that named no model (Telegram, cron, the agent inbox, Projects, a plain `/api/chat` call) ran on the seed model of the last chat profile, not on the model the operator picked in Main chat. `auto` could be chosen without a TypeSafe key, in which case it quietly did nothing. And unattended runs asked Jev whatever the setting said.

## Decision

- **Main chat's pick is the default model.** A run that names no model uses `chat_model_choice`: its profile when the run names no profile either, and its model when the run's profile is that profile. If the pick does not resolve, the previous order applies: the last Main chat profile, then the first profile that resolves. Saving a pick takes effect on the next run without rebuilding the engine.
- **Auto needs a TypeSafe key.** `agent.model_selection` stays `auto` or `manual` in `config.toml`, but runs use the effective selection: `auto` only when a TypeSafe key is set (`credentials.toml` or `TYPESAFE_API_KEY`), otherwise `manual`. Choosing `auto` through `PATCH /api/config` or `rushdino configure --model-selection auto` without a key is refused; on a terminal `configure` asks for the key. `GET /api/config` reports `agent.effective_model_selection` and `agent.typesafe_key_set`.
- **Manual means no Jev routing, unattended runs included.** In `manual`, unattended runs keep Main chat's model instead of asking Jev (this replaces ADR 0021's "whatever `agent.model_selection` says"). An Agent's pinned model or tier still wins, and a Workflow still uses the model it pinned.
- **In auto, Main chat's pick is Jev's fallback.** When Jev fails or times out, the run uses Main chat's model rather than the profile's seed model. The web chat sends no model in `auto`, so Jev routes its messages; picking a model in a picker still switches to `manual` (ADR 0025).

## Consequences

- Telegram and other unattended work follow the model the operator sees selected in Main chat.
- A headless install without a TypeSafe key behaves as `manual` even though `auto` is the stored default; `rushdino start` and `configure` print which mode is in effect and why.
- Settings → General → Models in the web workspace offers Auto only after a key is saved.
- `per_run_models::runs_without_a_model_use_the_main_chat_pick_and_auto_needs_a_key` covers the default model, the refused `auto`, and a new pick taking effect without a restart; it writes `main_chat_default_model.json`. `headless_setup` covers the CLI flags.
