# System Learning performance smoke

The preserved Project-pilot native server bundle was compared with the extended system server using the repository benchmark harness and disposable homes. Both are debug builds. The baseline binary was verified to contain Project review routes and no `/api/learning-lessons` route; binary hashes and raw measurements are in [system-performance.json](system-performance.json).

| Metric | Pilot | System Learning |
| --- | ---: | ---: |
| Mock Main turn p50 | 12.767 ms | 11.868 ms |
| Mock Main turn p95 | 20.309 ms | 20.404 ms |
| Provider calls per turn | 1 | 1 |
| Idle physical footprint | 26 MB | 25 MB |
| Peak RSS | 62.2 MB | 64.4 MB |

This is a short smoke measurement (10 turns, 2 cold/warm boots) on a busy machine, with no approved lessons. It does not demonstrate a speedup or rule out a small regression. Reading guidance adds no LLM call to a normal turn; active lesson text adds prompt tokens within the configured guidance budget. Real-model output quality and release performance remain unmeasured.

The harness was `scripts/benchmark.py` with only its binary-path selection redirected to the preserved/debug binaries, using `--skip-build --boots 2 --requests 60 --chat-turns 10 --concurrency 1 8 --load-seconds 1 --load-rounds 1 --idle 2 --settle 1`. Use the unmodified script for a release-profile measurement after building the branch.
