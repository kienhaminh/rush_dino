# Metrics cost estimates

Metrics totals and cost timelines combine LLM and recorded tool API estimates. Tool API usage is grouped by service and operation. Each HTTP request is recorded independently of tool logs, including individual queries in a batched web search.

Service rates verified on 2026-09-28:

| Service | Estimate | Source |
| --- | --- | --- |
| Brave web search | $0.005 per successful request to the canonical Brave endpoint | [Brave](https://brave.com/search/api/) |
| Gemini 3.1 Flash Image | $0.50 per million input tokens, $3 per million text/thinking output tokens, $60 per million image output tokens | [Google](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.1-flash-image) |
| TypeSafe Jev 1.13 | $0.042 per million input tokens; output tokens are free | [TypeSafe](https://docs.typesafe.ai/models) |

Gemini requires token counts by output modality; TypeSafe requires response model `jev-1.13.0` and input token usage. Successful responses are recorded before parsing or saving, so local failures retain provider usage. HTTP rejections are excluded; transport failures remain unpriced because delivery is unknown.

Metrics explicitly shows unpriced costs and excludes them from numeric estimates. Published standard rates, stored at request time, precede credits, discounts and free allowances. Estimates are usage accounting, not invoices or spend approval gates.

Tracking covers instrumented requests from this version onward. Historical logs cannot reconstruct billable requests or image tokens. Arbitrary MCP servers and scripted API calls lack a billing contract and are excluded.

Repeatable verification: `RUSTC_WRAPPER= cargo test -p rushdino-server --test it service_metrics::` writes `target/tmp/service-metrics.json` using mock HTTP services and a temporary runtime home.

## Subscription quota

Metrics reads live account quota for every OpenAI ChatGPT/Codex and Anthropic Claude OAuth profile without inference. Quota includes activity outside RushDino and ignores the historical date range. Subscription calls are excluded from per-token USD estimates.

OpenAI windows come from the Codex account usage endpoint (`/backend-api/wham/usage`), including primary, secondary, code-review and additional feature limits when reported. Claude windows come from `/api/oauth/usage`, including five-hour, weekly and model-specific weekly limits when reported. Claude's OAuth endpoint is not a public API contract; unavailable or changed responses are shown as unavailable rather than estimated from token counts.

The server checks quota about every minute, even with Metrics closed; the open screen also reloads every minute. Snapshots cache for 60 seconds per profile and credential/endpoint fingerprint. Errors preserve stale observations with the same backoff. Credential changes or disconnection clear the old account snapshot. Reset times do not imply a full refill until the provider reports it. API-key profiles are excluded.

Repeatable verification: `RUSTC_WRAPPER= cargo test -p rushdino-server --test it subscription_metrics::`. The test verifies background success and failure without a Metrics request, uses isolated local provider fixtures and writes `target/tmp/subscription-metrics.json` with initial, stale and changed-account responses.
