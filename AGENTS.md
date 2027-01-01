# Working style

- Fit the approach to the task and preserve unrelated edits; verify delegated findings against source and validate the integrated result.
- Judge pushback on its merits: defend sound reasoning, investigate uncertainty, or name and fix mistakes directly.
- Pivot within task scope around obstacles; stop only for user instructions, policy, or a real technical dependency.
- State a 1–2 sentence plan before starting, and post a short update alongside tool calls when starting a major phase, pivoting, or launching slow work.

## Design & structure

- Understand the codebase layout, boundaries, and end-to-end flow before editing, then design a cohesive change that fits the whole architecture.
- Write focused tests in `<crate>/tests/` first to lock down observable behavior, invariants, and real failure/recovery paths—never test trivial wiring, defaults, or private implementation details.
- Keep one independent test per distinct behavior; prefer real local state (temporary SQLite/files) over mocks, mocking only at external boundaries (network, LLM, clock).
- Keep edits minimal and surgical—consolidate shared logic into one canonical abstraction and retain only active code paths.
- Encapsulate each domain and integration behind one boundary interface; extend existing abstractions when adding variants, introduce a new interface only when the existing contract cannot express it, and keep callers free of variant branching.
- Default symbols to private or `pub(crate)`—expose `pub` only for real external callers (never solely for tests), and avoid pass-through wrappers or speculative indirection.
- Before naming new files, types, schemas, or routes, consult [GLOSSARY.md](GLOSSARY.md) and sibling modules (never copy retired legacy names): use 1-word file, module-scoped, and REST resource segment names (no hyphenated compounds or verb suffixes), 2-word unambiguous public types and re-exports, canonical suffixes (`New<X>`, `<X>Update`, `<X>Store`, `*Query`, `*Request`), and methods on owning structs over `build_*` free functions.
- Give each file one clear responsibility, group cohesive modules into domain folders, put pure shared utilities in helper modules, and keep `mod.rs` to declarations and re-exports only.
- Centralize each crate's tunable constants in `src/constants.rs`, and keep shared cross-crate protocol constants in one shared crate.
- Back state with minimal single-source schemas; return recoverable tool errors so bots can adapt or ask the user.

## Project conventions

- Treat `crates/agent/skills/` as product-bot skills only.
- Docs: consult [user docs](https://docs.rushdino.app) and update [landing/content/docs/](landing/content/docs/) when user-facing behavior changes.
- UI: follow [DESIGN_RULES.md](DESIGN_RULES.md) and reuse shared components/tokens first; in `crates/desktop/`, place shared components under `src/theme/` and run Cargo from `crates/desktop/`.
- Prompts: keep prompts in Markdown separate from code, shared rules separate from editable bot instructions, provider settings out of prompts, operator instructions and tool contracts intact, each rule in one place, and the prompt cache prefix stable across turns.
- Git: after merging a task branch into `dev`, remove its worktree and delete its local and remote branch.
- Changelog: add one short user-facing bullet (`* <Area>: <visible change>`) under `## Unreleased` in [CHANGELOG.md](CHANGELOG.md), combining follow-ups into one bullet.

## Verification

- Iterate with targeted tests; before finishing, audit newly added symbol names and `pub` visibility against [GLOSSARY.md](GLOSSARY.md) and sibling modules, and scope fmt, Clippy, and tests to affected crates (`scripts/check.sh focus <crate-dir> [--lib] [test-substring]` or `scripts/check.sh focus scripts [test_module]`).
- Run `scripts/check.sh` only before merging into `dev`; reserve `scripts/check.sh full` for nightly checks.
- Before committing, run `cargo fmt --all` at root and `cargo fmt` in `crates/desktop/`; report what was verified and any limits.
