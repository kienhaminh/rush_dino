# OpenCode

RushDino can use the models of [OpenCode Zen](https://opencode.ai/docs/zen/) (pay per token) and
[OpenCode Go](https://opencode.ai/docs/go/) (monthly subscription) with one OpenCode API key.

## Connect

In the web Settings → Providers, choose **Add provider**, pick **OpenCode**, enter a default
model such as `glm-5.3` and paste the key from the OpenCode Console. Leave the base URL empty for
Zen; enter `https://opencode.ai/inference/go` for Go. From the CLI:

```sh
rushdino configure --provider opencode --model glm-5.3 --api-key-stdin
rushdino configure --provider opencode --model kimi-k2.7-code --base-url https://opencode.ai/inference/go --api-key-stdin
```

The key is stored in `credentials.toml`. OpenCode profiles accept only API-key authentication.

## Routing

OpenCode serves each model over the API its upstream speaks. RushDino routes every request by
the model it names:

| Model family | Endpoint under the base URL | Auth header |
|---|---|---|
| OpenAI-compatible (GLM, Kimi, DeepSeek, Qwen, …) | `/openai/v1/chat/completions` | `Authorization: Bearer` |
| OpenAI (GPT, Grok, Muse) | `/openai/v1/responses` | `Authorization: Bearer` |
| Anthropic (Claude, some MiniMax and Qwen) | `/anthropic/v1/messages` | `x-api-key` |

Gemini and Jev models are not offered because RushDino has no transport for them. A profile or
request naming one, or a model the plan does not list, is refused before any request is sent.

## Model list

RushDino reads the live list from `<base URL>/v1/models` and the family, name, context window and
price of each model from the `opencode` or `opencode-go` provider on
[models.dev](https://models.dev/api.json). It syncs when a profile is saved or verified, and a
background task checks every OpenCode profile at startup and every 5 minutes after: it fetches
when the cached list is older than 6 hours or a failed sync is due a retry (5 minutes later), and
applies changed routes to the running engine without a restart. The result is cached in
`model-catalogs/opencode-<hash>.json` under the RushDino home. The model picker shows `Free` for models whose input and output prices are both zero.

When OpenCode cannot be reached, the last synced list is kept; before the first sync, the snapshot
in `crates/providers/src/opencode/models.rs` is used. When models.dev cannot be reached, live
models keep the routing from the last sync, then from the snapshot; a model known to neither is
left out. Point `opencode_metadata_url` in `config.toml` at a mirror to use another metadata
source.

Zen per-token prices are in `crates/common/data/provider-model-prices.json`; Go is metered by
tokens like other subscriptions, so USD caps do not apply to it.

## Verify

```sh
cargo test -p rushdino-providers --test it opencode_transport::
cargo test -p rushdino-server --test it opencode::
```

The server test writes `target/tmp/opencode-routing.json` with the Zen and Go catalog sizes and
the reply from each routed endpoint, and `target/tmp/opencode-live-catalog.json` with the synced
list, the list kept through an outage and the list built without models.dev.
