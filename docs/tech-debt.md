---
title: "Tech debt"
---

Gaps shipped on purpose in the core (chat with a team: conversations, the agent runtime, providers, safety, tracing, Memory, Dreaming and the operator's app), one line each. A Space tracks its own. Delete an entry when it is fixed; add the reason and the way to close it in the commit or issue that records it.

Order of work: the core first, following the adopted list in [Fast local chat](architecture.md#fast-local-chat).

## Agent runs

- **The static prompt layers use the default Anthropic cache lifetime**; the one-hour lifetime is unmeasured.

## Memory read on every chat turn

- **Recall hints and memory search match keywords via SQLite FTS5 BM25 rather than semantic similarity**, missing paraphrases without shared stemmed tokens.

## Providers and auth

- **OpenCode routing was checked against mock servers only.**
- **OpenCode Gemini models are not offered.**

## Automatic release updates

- **Release signing key awaits provisioning.** Ed25519 manifest verification (`SHA256SUMS` + `SHA256SUMS.sig`) and `RELEASE_SIGNING_KEY` workflow signing are implemented, but the repository secret and pinned verifying key in `TRUSTED_SIGNING_KEYS` have not been provisioned yet.

## Board

- **The Board reads a task's Space from its labels** (`build:` and the other Space prefixes), not from a task field, so a task without one is in no Space view.
