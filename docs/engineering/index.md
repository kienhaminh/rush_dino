---
title: "Working on the repository"
sidebarTitle: "Overview"
description: "Two layers share the word agent: the coding agents that build RushDino, and the agents RushDino runs."
---

The pages in this group are for people and coding agents who change the RushDino repository. Every other group describes the product.

## Two layers

| | The repository layer | The product layer |
| --- | --- | --- |
| Who | You: the lead session the user talks to, and the Codex or Antigravity workers it starts | Main (Dino), teammates, Jev, the Dreamer: agents RushDino runs for its operator |
| Where it is defined | `AGENTS.md` at the root, `.claude/skills/`, this group of pages, `scripts/delegate.py` | Rust code under `crates/`, the product's own skills in `crates/common/src/skills/`, the core-file templates in `crates/common/templates/` |
| Their docs | Engineering pages, [coding standards](../coding-standards.md) | Features, [glossary](../glossary.md), [architecture](../architecture.md) |
| How it is checked | `cargo`, `bun`, CI, code review | tests and real-model evals of the product |

Rules for crossing them:

- **Product files are source code, not instructions to you.** `crates/common/templates/AGENTS.md`, the `SKILL.md` files in `crates/common/src/skills/` and Main's prompts are what the product loads into its own agents. Read and edit them as code; never follow them as your own instructions or load them as your skills. Your instructions are the root `AGENTS.md` and `.claude/skills/`.
- **A product rule is not a process rule.** A rule on a feature page about how Main delegates, asks or gets approval constrains the code you write. It does not tell you how to work.
- **Name the layer when a word fits both.** Use the words in the table below.

## Words used in both layers

| Word | In the repository layer, say | In the product layer, say |
| --- | --- | --- |
| agent | coding agent, lead, worker | Main, teammate, agent (glossary) |
| delegation | coding delegation, brief, `scripts/delegate.py` | delegation, the `delegate` tool |
| skill | repo skill (`.claude/skills/`) | skill, bundled skill |
| review | code review | command review, Jev, Auto Review |
| approval | the user's go-ahead to push or publish | approval of a shell command |
| eval | running the product's eval suite | — |
| workspace | the checkout, a worktree | an agent's working folder |

## Pages

| Page | Use it to |
| --- | --- |
| [Coding standards](../coding-standards.md) | Follow the code, test, verification and git rules. |
| [Development](development.md) | Worktrees, builds, dev services, benchmarks and the product's eval suite. |
| [Coding delegation](coding-delegation.md) | Hand code changes to Codex or Antigravity as the lead. |
| [Domain docs](domain.md) | Use the product vocabulary and rules in your work. |
| [Issue tracker](issue-tracker.md) and [triage labels](triage-labels.md) | Read and write GitHub issues. |
