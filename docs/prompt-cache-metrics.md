# Prompt cache effectiveness

Metrics shows the measured input of each model call in a selected conversation and date range. The dashed line is total input, including cached input. The solid line is total input minus tokens read from cache. Their shaded difference is the cache read count. Cache writes remain in the solid line because they were not read from an existing cache.

The cache hit percentage is total cache reads divided by total input for calls that report valid cache counts. Missing reports are excluded from that percentage and leave gaps in the solid line; a reported zero is included. Providers report tokens, so this does not count cached messages or reconstruct the cost of resending an unsummarized conversation. Context reductions are visible in input size but are not classified as cache hits.

The source is retained `llm_call` trace spans with provider-reported input (`breakdownScaled=true`). Estimated fallback usage and trace rollups are excluded. One chat message can produce multiple model calls. The chart shows up to 500 latest calls; its summary covers all retained measured calls in the selected period. Deleted or expired traces are not reconstructed.

Repeatable E2E verification: `RUSTC_WRAPPER= cargo test -p rushdino-server --test it prompt_cache_metrics::` writes `target/tmp/prompt-cache-metrics.json`. To decode that response with the Swift models and render the chart, run `RUSHDINO_PROMPT_CACHE_ARTIFACT="$PWD/target/tmp/prompt-cache-metrics.json" RUSTC_WRAPPER= ./scripts/build-and-run.sh smoke`. The smoke runner uses a temporary runtime home and writes `target/tmp/prompt-cache-metrics.png`.
