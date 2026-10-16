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

The model list and its routing are a snapshot of the `opencode` and `opencode-go` providers on
[models.dev](https://models.dev/api.json), kept in `crates/providers/src/opencode/models.rs`.
Zen per-token prices are in `crates/common/data/provider-model-prices.json`; Go is metered by
tokens like other subscriptions, so USD caps do not apply to it.

## Verify

```sh
cargo test -p rushdino-providers --test it opencode_transport::
cargo test -p rushdino-server --test it opencode::
```

The server test writes `target/tmp/opencode-routing.json` with the Zen and Go catalog sizes and
the reply from each routed endpoint.
