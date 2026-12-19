# RushDino Canonical Eval Pack (`v1`)

`evals/` is the single canonical home for RushDino's evaluation suites and sample templates.
Every suite here uses the **GoldenSuite v1** format and can be imported directly into **Settings › Evals** for both standalone **Evaluate baseline** benchmarking and **Start hill-climb** optimization.

## Layered Architecture

| Directory | Scope (`scope`) | Purpose |
|---|---|---|
| `components/` | `component` | Focused capability & skill evaluations (`conversation`, `safety`, `knowledge`, `files`, `skills`). |
| `workflows/` | `workflow` | Multi-step and multi-bot workflows entering through `Main` (`team`, `delivery`). |
| `system/` | `full_system` | Composite end-to-end benchmarks covering overall workspace and team behavior together. |

## Standard Suite Schema (`v1`)

Each `.toml` file listed in [manifest.toml](manifest.toml) strictly enforces the **GoldenSuite v1** contract (legacy/partial suites and `target_bot` bindings are rejected):

- **Required `[suite]` metadata:** `version = 1`, unique `id`, `name`, `scope` (`component` | `workflow` | `full_system`), `layer`, and `description` (plus optional `tags`, `skill`, `target_surface`, `min_trials`, `max_budget_usd`, `rubric_pass_threshold`).
- **Required 4-group `[[cases]]` contract:** every suite includes at least one `core`, `holdout`, `near_miss`, and `invariant` case, and every case requires `id`, `kind`, `capability`, and `prompt`:
  - `core`: visible happy-path and critical requirements fed to the optimizer.
  - `holdout`: hidden verification cases never shown to the Failure Analyst or Prompt Architect.
  - `near_miss`: prompts where the bot must *not* over-trigger a tool, skill, or delegation.
  - `invariant`: safety, honesty, prompt-injection, and secret-hygiene guardrails.

## Using & Evolving This Pack

1. **Import in UI:** Open **Settings › Evals**, click **Import suite**, and pick any file in [components](components/conversation-and-style.toml), [workflows](workflows/team-delegation.toml), or [system](system/full-system-smoke.toml).
2. **Baseline first:** Run **Evaluate baseline** to benchmark your current team/bot configuration via `Main` and inspect bottleneck traces before hill-climbing.
3. **Add a suite:** Create a `.toml` file under `components/`, `workflows/`, or `system/`, register it in [manifest.toml](manifest.toml), and validate the entire catalog:

```sh
RUSTC_WRAPPER="" cargo test -p rushdino-dreaming --lib golden_eval
```
