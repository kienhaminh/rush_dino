# Metrics cost estimates

Metrics adds recorded tool API estimates to LLM estimates in its total and cost timeline. Tool API usage is grouped by service and operation. It records individual HTTP requests, including queries within a batched web search, independently of tool logs.

Service rates verified on 2026-09-28:

| Service | Estimate | Source |
| --- | --- | --- |
| Brave web search | $0.005 per successful request to the canonical Brave endpoint | [Brave](https://brave.com/search/api/) |
| Gemini 3.1 Flash Image | $0.50 per million input tokens, $3 per million text/thinking output tokens, $60 per million image output tokens | [Google](https://ai.google.dev/gemini-api/docs/pricing#gemini-3.1-flash-image) |
| TypeSafe Jev 1.13 | $0.042 per million input tokens; output tokens are free | [TypeSafe](https://docs.typesafe.ai/models) |

Gemini estimates require token counts separated by output modality. TypeSafe estimates require the response model `jev-1.13.0` and input token usage. Successful responses are recorded before parsing or saving their content, so subsequent local failures still retain provider usage. HTTP rejections are excluded; transport failures have an unknown cost because delivery cannot be established.

Unknown costs remain unpriced and are excluded from the numeric estimate. They are shown explicitly in Metrics. Estimates use published standard rates before account credits, discounts, or free allowances. Prices are stored at request time. This is usage accounting, not a provider invoice or a spend approval gate.

Tracking covers instrumented requests from this version onward. Historical tool logs cannot reconstruct billable request counts or image token usage. Arbitrary MCP servers and API calls made through scripts have no billing contract and are outside the service estimate.

Repeatable verification: `RUSTC_WRAPPER= cargo test -p rushdino-server --test service_metrics` writes `target/tmp/service-metrics.json` using mock HTTP services and a temporary runtime home.

## Subscription quota

Metrics displays live quota for every configured OpenAI ChatGPT/Codex and Anthropic Claude OAuth profile. It reads account usage without making an inference request; quota includes activity outside RushDino and does not follow the selected historical date range. Subscription calls remain excluded from per-token USD estimates.

OpenAI windows come from the Codex account usage endpoint (`/backend-api/wham/usage`), including primary, secondary, code-review and additional feature limits when reported. Claude windows come from `/api/oauth/usage`, including five-hour, weekly and model-specific weekly limits when reported. Claude's OAuth endpoint is not a public API contract; unavailable or changed responses are shown as unavailable rather than estimated from token counts.

The server checks quota in the background about once per minute, even when Metrics is closed. The open Metrics screen reloads every minute. Snapshots are cached for 60 seconds per profile and credential/endpoint fingerprint. Errors preserve the previous observation as stale and receive the same backoff; changing credentials or disconnecting clears the old account snapshot. Reset times do not imply a full quota refill until a provider reports it. API-key profiles are excluded.

Repeatable verification: `RUSTC_WRAPPER= cargo test -p rushdino-server --test it subscription_metrics::`. The test verifies background success and failure without a Metrics request, uses isolated local provider fixtures and writes `target/tmp/subscription-metrics.json` with initial, stale and changed-account responses.
