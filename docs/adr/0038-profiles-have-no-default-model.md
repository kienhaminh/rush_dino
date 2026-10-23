# Provider profiles have no default model

Status: accepted. Amends ADR 0021, ADR 0025 and ADR 0032.

## Context

Every provider profile carried a `default_model`. The Settings form required one, the chat picker offered "Profile default" as a choice, and `chat_model_choice.model = null` meant "follow it". The operator therefore picked a model twice: once when adding the profile, again in chat. The two could drift apart, and the default quietly decided what background work, connection tests and Trials ran.

## Decision

- **A profile is a connection, not a model.** `ProviderProfile` and the add/edit APIs have no `default_model`; `rushdino configure --model` and the CLI prompt set the chat choice instead.
- **Main chat's pick is the only model.** `chat_model_choice.model` is required. A run, background task, Trial, judge or connection test that names no model uses the pick when it is on that profile; otherwise it fails with "Choose a model for <profile> in chat first". There is no per-kind fallback. The engine starts once a pick resolves; the first pick saved while no engine runs starts it.
- **Picking a profile browses it.** The chat picker shows a profile's models when it is chosen and saves a choice only when a model is picked.
- **Explicit models must be listed** in the profile's catalog, except for Ollama and OpenAI/Anthropic profiles with a custom base URL, whose catalogs cannot know their models; the picker accepts a typed model ID for those.
- **Promotions write the chat pick.** A Variant whose model wins replaces `chat_model_choice` instead of a profile's default.
- The key-derived `openai`/`anthropic`/`ollama` profiles keep their top-level `[openai].model`-style settings; they are the legacy key path, not profiles.

## Consequences

- Loading an older `config.toml` keeps the model it ran: a pick with no model takes its profile's old default, and a config that never picked takes the first profile's. Saving drops `default_model`; an older binary cannot read the result.
- Test connection on a profile that is not Main chat's needs a pick on it first.
- `load_tests.rs` covers the migration.
