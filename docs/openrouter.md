# OpenRouter

In the desktop app, open Settings → Providers and choose **Sign in with OpenRouter**
and press **Open sign-in page**, or add a connection with an API key. The key is
saved in `credentials.toml`; the profile and chosen default model are saved in
`config.toml`. Select this connection and a model in
the chat model picker; background work follows the last connection picked there.

Browser sign-in uses OpenRouter's PKCE S256 flow. RushDino starts a loopback
callback listener on a free localhost port before opening the browser. OpenRouter
returns an authorization code and state; the server checks the callback and state,
then exchanges the code at `/api/v1/auth/keys` for a user-controlled API key.
The profile uses API-key authentication after connection, with `openrouter/auto`
as its default model. No API key is returned to the desktop client.

Sign-in sessions are single-use and expire after five minutes. Cancel closes the
callback listener and discards the pending server session, then returns the
popup to **Open sign-in page**. Cancel from that initial state closes the popup.
Opening the sign-in page again starts a new session. Failed sign-in does not
create a profile. Existing manual-key profiles and their custom base URLs
continue to use the manual connection form.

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
cargo test -p rushdino-server --test it openrouter_oauth::
cargo test -p rushdino-server --test it openrouter::
cargo test -p rushdino-server --test it openrouter_discovery::
```

The sign-in test exercises PKCE exchange, callback/state rejection, expiry,
replay, cancellation during exchange, missing keys and upstream errors. Its
receipt is `target/tmp/openrouter-oauth.json`. The Swift checks exercise the
API contract and a real loopback callback receiver:

```sh
cd macos
swift test --disable-sandbox --filter OpenRouterOAuthAPITests
```

The mock provides `#screen=settings&sec=providers&sheet=openrouter-signin` with
`smorlogin=idle|preparing|waiting|connecting|error`; `smorlogin=success` simulates
completion after pressing **Open sign-in page**. It never opens OpenRouter or
stores a key.

The catalog tests exercise synchronization, model admission and inference, invalid
authentication methods, catalog replacement, malformed responses, failed
requests and recovery from the persisted snapshot. The repeatable receipt is
`target/tmp/openrouter-sync.json`.
Discovery coverage includes baseline handling, new stealth and free models,
paid-to-free changes, invalid pricing, removal/reappearance, restarts and cache
migration. Its receipt is `target/tmp/openrouter-discovery.json`.

API contracts follow the [OpenRouter model catalog](https://openrouter.ai/docs/api/api-reference/models/get-models)
and [chat completions](https://openrouter.ai/docs/api/api-reference/chat/create-a-chat-completion).

Browser sign-in follows the [OpenRouter OAuth PKCE guide](https://openrouter.ai/docs/guides/overview/auth/oauth).
