# OpenRouter

## Connect

In Settings → Providers, choose **Sign in with OpenRouter** → **Open sign-in page**,
or add an API-key connection. Select the connection and model in the chat picker.
Background work uses the profile of the last Main request that named one, falling
back to the first profile that resolves. Keys live in `credentials.toml`; profiles and
the chat model live in `config.toml`. A profile has no model of its own
([ADR 0038](adr/0038-profiles-have-no-default-model.md)).

Browser sign-in uses PKCE S256. Before opening the browser, RushDino starts a
loopback listener on a free localhost port. The server validates the callback and
state, then exchanges the code at `/api/v1/auth/keys` for a user-controlled API key.
The resulting profile uses API-key authentication; choose its model in chat.
The desktop client never receives the key.

Sessions are single-use and expire after five minutes. Cancel closes the listener,
discards the session and returns to **Open sign-in page**; Cancel there closes the
popup. Reopening starts a new session. Failed sign-in creates no profile. Existing
manual-key profiles, including custom base URLs, keep the manual connection form.

OpenRouter uses `https://openrouter.ai/api/v1/chat/completions`. Model IDs retain
their vendor namespace, such as `openrouter/auto`. All Agent model tiers use the
chat model unless the Agent pins a model ID.

## Model catalog

The public `/models` catalog syncs on startup, when adding a connection, every six
hours, and when opening a stale model list. Settings also offers manual sync.
Failures retry after five minutes and preserve the last successful catalog across
restarts. Empty or malformed responses never replace it.

Snapshots in the runtime home's `model-catalogs/` are separated by API base URL
and contain no keys. They include text model IDs, names, descriptions, context
windows, reasoning support and free-model discovery metadata. Sync does not
validate credentials or establish account inference access.

## Free-model discovery

Settings → Providers lists **New free models**, stealth first, with **Use model**
for chat. Menus label models **Free**, **Stealth** and **New**; selection never
changes automatically. While visible, this section reloads the server catalog
every minute without forcing remote sync or changing its six-hour interval.

**Free** requires present prompt/completion prices and valid zeros for every
reported charge; `:free` alone is insufficient. **Stealth** uses the `stealth/`
namespace or an explicit stealth-model description, excluding former stealth
models. This catalog heuristic does not independently verify model identity.

After the baseline, newly encountered free models and paid-to-free models receive
a timestamp and a seven-day **New** label. The first sync establishes the baseline,
labelling only models created by OpenRouter within the last seven days as new.
History survives restarts and removal/reappearance, retaining original timestamps.
Older cache formats establish a new baseline on the next successful sync; failures
preserve both catalog and history.

## Verification

Integration tests use a disposable home and mock API:

```sh
cargo test -p rushdino-server --test it openrouter_oauth::
cargo test -p rushdino-server --test it openrouter::
cargo test -p rushdino-server --test it openrouter_discovery::
```

| Receipt | Coverage |
| --- | --- |
| `target/tmp/openrouter-oauth.json` | PKCE exchange, callback/state rejection, expiry, replay, cancellation during exchange, missing keys, upstream errors |
| `target/tmp/openrouter-sync.json` | Sync, model admission/inference, invalid authentication methods, catalog replacement, malformed responses, failures, persisted-snapshot recovery |
| `target/tmp/openrouter-discovery.json` | Baseline, new stealth/free models, paid-to-free changes, invalid pricing, removal/reappearance, restarts, cache migration |

Swift checks exercise the API contract and a real loopback receiver:

```sh
cd macos
swift test --disable-sandbox --filter OpenRouterOAuthAPITests
```

The mock provides `#screen=settings&sec=providers&sheet=openrouter-signin` with
`smorlogin=idle|preparing|waiting|connecting|error`; `smorlogin=success` simulates
completion after pressing **Open sign-in page**. It never opens OpenRouter or
stores a key.

API contracts follow the [OpenRouter model catalog](https://openrouter.ai/docs/api/api-reference/models/get-models),
[chat completions](https://openrouter.ai/docs/api/api-reference/chat/create-a-chat-completion)
and [OAuth PKCE guide](https://openrouter.ai/docs/guides/overview/auth/oauth).
