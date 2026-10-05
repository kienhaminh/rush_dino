# OpenRouter

In the desktop app, open Settings → Providers and add an OpenRouter connection
with an API key. The key is saved in `credentials.toml`; the profile and chosen
default model are saved in `config.toml`. Select this connection and a model in
the chat model picker, or select it for background work.

OpenRouter uses `https://openrouter.ai/api/v1/chat/completions`. Model IDs retain
their vendor namespace, for example `openrouter/auto`. Authentication uses an
API key. Agent capability tiers use the profile's default model; an agent can
also pin a model ID.

The server synchronizes the public `/models` catalog on startup, when a
connection is added, and every six hours. Opening the model list also refreshes
a stale catalog. Settings provides a manual sync action. Failed requests retry
after five minutes and preserve the last successful catalog, including across
server restarts. Empty or malformed responses never replace that catalog.

Snapshots live under `model-catalogs/` in the runtime home, separated by API base
URL, and contain no API keys. They include text model IDs, names, descriptions,
context windows, reasoning support and free-model discovery metadata. A catalog sync does not validate an API
key or establish that inference is available for an account.

Settings → Providers lists **New free models**, with stealth models first, and
offers a **Use model** action for chat. Model menus also show **Free**, **Stealth**
and **New** labels. The app never changes the selected model automatically. While
this settings section is visible, it reloads the server's catalog every minute;
this does not force a remote sync or change the six-hour refresh interval.

A model is free only when its prompt and completion prices are present and all
reported charges are valid zero values. A `:free` suffix alone is insufficient.
Stealth detection uses the `stealth/` namespace or an explicit stealth-model
description, excluding descriptions of former stealth models. This is a catalog
heuristic, not independent verification of a model's identity.

After a baseline is established, newly encountered free models and models that
become free receive a discovery timestamp. Their **New** label lasts seven days.
The first sync establishes the baseline without labelling all existing free
models new; models created by OpenRouter within the last seven days are included.
Discovery history survives restarts and temporary removal from the catalog, so a
reappearing model keeps its original timestamp. Older cache formats establish a
new baseline on the next successful sync. Failed syncs preserve both the catalog
and its discovery history.

The integration test uses a disposable home and a mock OpenRouter API:

```sh
cargo test -p rushdino-server --test it openrouter::
cargo test -p rushdino-server --test it openrouter_discovery::
```

It exercises catalog synchronization, model admission and inference, invalid
authentication methods, catalog replacement, malformed responses, failed
requests and recovery from the persisted snapshot. The repeatable receipt is
`target/tmp/openrouter-sync.json`.
Discovery coverage includes baseline handling, new stealth and free models,
paid-to-free changes, invalid pricing, removal/reappearance, restarts and cache
migration. Its receipt is `target/tmp/openrouter-discovery.json`.

API contracts follow the [OpenRouter model catalog](https://openrouter.ai/docs/api/api-reference/models/get-models)
and [chat completions](https://openrouter.ai/docs/api/api-reference/chat/create-a-chat-completion).
