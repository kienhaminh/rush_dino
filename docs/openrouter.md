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
context windows and reasoning support. A catalog sync does not validate an API
key or establish that inference is available for an account.

The integration test uses a disposable home and a mock OpenRouter API:

```sh
cargo test -p rushdino-server --test it openrouter::
```

It exercises catalog synchronization, model admission and inference, invalid
authentication methods, catalog replacement, malformed responses, failed
requests and recovery from the persisted snapshot. The repeatable receipt is
`target/tmp/openrouter-sync.json`.

API contracts follow the [OpenRouter model catalog](https://openrouter.ai/docs/api/api-reference/models/list-all-models-and-their-properties)
and [chat completions](https://openrouter.ai/docs/api/api-reference/chat/create-a-chat-completion).
