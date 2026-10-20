# Vercel AI Gateway

RushDino can use the models of [Vercel AI Gateway](https://vercel.com/docs/ai-gateway) with one
AI Gateway API key. The gateway speaks the OpenAI Chat Completions API and routes each request
to the vendor named in the model id, such as `anthropic/claude-sonnet-5.5` or `openai/gpt-6-sol`.

## Connect

In the web Settings → Providers, choose **Add provider**, pick **Vercel AI Gateway**, keep or
change the default model and paste the key from the Vercel dashboard. Leave the base URL empty for
`https://ai-gateway.vercel.sh/v1`. From the CLI:

```sh
rushdino configure --provider vercel --model anthropic/claude-sonnet-5.5 --api-key-stdin
```

The key is stored in `credentials.toml`. Vercel AI Gateway profiles accept only API-key
authentication.

## Models

The model list comes from the gateway's `GET /models`. RushDino keeps only `language` models,
marks a model free when its input and output prices are zero, and caches the list in
`model-catalogs/` for six hours; Sync catalog refreshes it. When the gateway is unreachable the
last good list stays in use.

Usage is recorded under the `vercel` provider. The bundled price table has no gateway rates, so
cost estimates for these runs are zero.
