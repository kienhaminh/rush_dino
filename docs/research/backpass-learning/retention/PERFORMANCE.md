# Epoch retention performance smoke

Compared preserved pre-retention and current debug servers using the repository benchmark harness, with only its binary-path selection redirected. Both ran against a mock provider in disposable homes: 2 cold/warm boots, 10 Main turns, 60 HTTP requests, concurrency 1/8, 1-second load, 2-second idle and 1-second settle. Raw measurements and binary hashes are in `performance.json`.

The feature was disabled by its default (0 days). This checks the added startup worker/config load and capture timestamp update, not the cost of garbage collection on a large database. Both completed all 10 turns with one provider call each. Before/after turn p50 was 18.324/13.142 ms and p95 35.272/16.895 ms. These short runs overlapped development activity; cold boot samples varied widely. They do not establish a speedup or rule out a small regression. No release or large-dataset performance claim is made.

Reproduce release measurements with `python3 scripts/benchmark.py` and compare its results with `--compare <baseline/results.json>`.
