# Manual retention performance smoke

Preserved pre-change and current debug binaries were measured with the repository benchmark harness redirected only to those binary paths. Raw measurements, parameters, and hashes are in `performance.json`. Both used disposable homes and a mock provider: 2 cold/warm boots, 10 Main turns, 60 requests, concurrency 1/8, 1-second load and 2-second idle.

Before/after Main turn p50: 10.693/12.643 ms; p95: 15.889/39.19 ms. Provider calls per turn: 1.0/1.0.

Retention was disabled by default. The worker skips database scans in that mode; this smoke checks startup and normal turns, not a large status query or enabled sweep. Short debug runs on a busy machine do not establish a speedup or rule out small regressions. No release or large-database performance claim is made.
