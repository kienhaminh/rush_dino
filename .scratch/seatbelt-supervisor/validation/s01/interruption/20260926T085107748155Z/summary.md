# S01 bounded validation result

Run: `20260926T085107748155Z`
Host: 26.5.2 / arm64
Backend: `unavailable`
Overall: **HARNESS_LIMITED**

Task/admin channels are disposable fixture protocols. No production CLI or Supervisor was exercised.

| Case | Status | Detail |
| --- | --- | --- |
| `harness_execution` | **HARNESS_LIMITED** | Interrupted before all validation cases completed. |

Outer fixture cleanup: **unconfirmed**; this is recorded separately from sandbox behavior.

Replay: `python3 scripts/headless-confinement/s01_probe.py`
