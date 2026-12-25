---
title: "Evals & System Hill-Climb Tuning"
description: "Import bot-agnostic TOML, JSON, or YAML eval suites, benchmark your current team from Main, and optimize bottlenecks with model selection and hard cost/token caps."
---

**Settings › Evals** lets you evaluate your entire RushDino setup as a single system entering through your primary bot (**Main**, default display name **Dino**) — whether you run 1 bot or a full team — and iteratively refine weak points with hill-climbing.

## Workflow: Suites, Baseline, and Hill-Climb

1. **Import a task-first suite:** Load `.toml`, `.json`, or `.yaml` / `.yml` files (or starter samples). Suites only need tasks, assertions, and four case groups (`core`, `holdout`, `near_miss`, `invariant`) — no bot or surface bindings required.
2. **Evaluate baseline:** Benchmark your current organization from `Main` across an isolated temporary workspace with synchronous in-memory peer delegation (`<= 2 hops`) and get a current-state bottleneck diagnosis without touching live sessions, boards, or memory.
3. **Start hill-climb:** In each iteration, the Failure Analyst selects the single highest-leverage bottleneck (`Main` or a delegated teammate's `bot_rules`, `bot_prompt`, or an installed `SKILL.md`), revises it through 3 phases + 5 Static Prompt Guards, checks Tier 1 (`core`/`near_miss`/`invariant`) before Tier 2 (`holdout`), and packages all kept improvements into one change bundle with 1-click rollback.

## Model Selection & Cost Controls

- **3-role model routing:** Pick separate models for **Bot execution**, **Rubric judge** (fast/cheap model recommended), and **Prompt optimizer**.
- **Pre-run estimates:** Displays estimated USD and token usage calculated from live provider rates before you launch a run.
- **Hard guardrails:** Enforces both a USD budget cap and a total token cap across every LLM turn, delegation hop, judge call, and optimizer call (protecting unpriced local/custom models automatically).

## Canonical `evals/` Repository Pack

All evaluation resources live under a single layered `evals/` directory at the repository root (`evals/manifest.toml`), strictly enforcing the **GoldenSuite v1** schema (no legacy schema or `target_bot` fields; `version = 1`, `id`, `name`, `scope`, `layer`, `description`, per-case `capability`, and all four case groups `core`, `holdout`, `near_miss`, `invariant` are required):

- **`evals/components/` (`scope = "component"`):** Focused suites for conversation & style, safety & boundaries, grounded knowledge & docs, workspace files, and individual skills.
- **`evals/workflows/` (`scope = "workflow"`):** Multi-step and multi-bot workflows entering through `Main` (team delegation, product delivery).
- **`evals/system/` (`scope = "full_system"`):** Composite end-to-end smoke suites evaluating the whole system together.

## Export real chats

To score what your bots actually did, export their chats: **Settings › Server › ⋯ › Export chats…** (pick a bot and a period), or `rushdino sessions export --out chats.jsonl` from the terminal.

The file has one JSON object per line, one line per conversation, with only what happened in the chosen period:

- `conversation` and `bot`: which chat it is and the bot whose turns it holds (`null` for background work such as routines).
- `messages`: every message in order, with thinking, the assistant's `toolCalls` (full arguments) and each tool message's `toolCallId` and full result.
- `runs`: each turn's model, input, output, error and timeline of `events`.
- `toolCalls`: every recorded tool call with its status, duration and Jev's `judge` scores (`relevance`, `argumentsAlignment`, `usefulness`, 0 to 1).

Messages, runs and tool scores are kept until you clear a chat or delete its bot. Detailed traces are not in the file: they are kept for `tracing.retention_days` (30 by default), and each message and run carries its `traceId` to look one up while it is still kept.

