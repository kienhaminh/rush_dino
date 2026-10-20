# Backpass-inspired system Learning verification

Historical record: Learning reviews and lessons were removed by [ADR 0035](../../adr/0035-dreaming-is-the-single-memory-writer.md), and the tests and commands below no longer exist. [Memory](../../design/memory.md) describes the current design.

The implementation covered Main and Project evidence, descendant tool activity, and operator-reviewed shared lessons frozen into subsequent Epochs. It did not edit skill files, knowledge records or runtime code automatically.

## Acceptance coverage

The signed production HTTP router E2E uses a local mock provider and disposable homes:

1. Project review selects eligible private Project work and rejects fabricated/foreign evidence. System review combines Main and Project roots while retaining tool/span/agent/Project provenance. Multiple tool citations never inflate root-run recurrence.
2. Provider calls have no tools, redact fixture credentials, use the spend ledger, respect kill/cap gates, and reuse unchanged reports. A changed tool excerpt invalidates the system cache. Saved evidence survives source deletion and server/database reopen.
3. A real Main run has no unapproved lesson. After approving shared and Main-only lessons, resetting the context lets the next real Main run use a new Epoch. Its provider request includes both lessons, while captured worker prompts include only shared guidance.
4. After a context reset, revocation removes guidance from the next real Main request and worker snapshot, without changing the historical Epoch. Those real Main runs subsequently enter the global analysis corpus.
5. Project-scoped, singleton and runtime-target findings cannot become shared lessons. Empty/oversized instructions, unknown records and duplicate active approvals are rejected.
6. With 3,002 active instruction characters, two concurrent 1,501-character approvals produce exactly one success and one conflict. The stored total remains 4,503, under the 6,000-character bound.

7. A tool-heavy corpus of 20 roots × 12 long tool spans reproduced a 1,134,121-byte request before the fix. The bounded collector now fits the aggregate context budget, reports omitted coverage, and rejects citations to sources it did not transmit.

The corpus fixtures use direct child tool spans; recursive depth and selection with more than 12 spans were reviewed in SQL but are not separately exercised. The mock verifies runtime behavior and quote provenance, not real-model causal judgments or recommendation quality.

## Artifacts

- [PR integration verification](PR-VERIFICATION.md): final checks after integration with Project PM and single Main chat on `dev`.

- [System round trip](system-learning.json): analyzed review, the two approved lesson records at activation, Main/worker Epoch contents, real provider request, and before/approved/revoked Epoch IDs. The lesson records are the activation snapshot; the test subsequently revokes them.
- [Bounded corpus](system-learning-bounded.json): tool-heavy coverage and serialized request size.
- [System evidence](system-learning-evidence.json): Main + Project tool evidence, rejected fabricated source, cache invalidation and persisted reports.
- [System page](system-learning.dark.png), [light](system-learning.light.png), [approval sheet](system-learning.approval.dark.png), and [tool evidence](system-learning.evidence.light.png).
- [Project report](report.json) and [real Project runtime](runtime-report.json): retained Project pilot artifacts.
- [Performance smoke](SYSTEM-PERFORMANCE.md): preserved pilot versus system debug binaries, measurements and limits.
- [Verification manifest](verification.json): checks and artifact hashes.

Native screenshots render production SwiftUI views from the saved E2E report. This is a deterministic rendering check, not a click-through UI test. Native smoke also exercises the typed Project/system API, history separation and the absence of automatically activated lessons.

At the system Learning stage, before the later retention and Project PM integration: `cargo check` and strict Clippy passed; the full Rust suite passed 562 tests (2 ignored), including five Project and four system Learning E2E scenarios. Swift passed 108 tests; the full native bundle smoke and system/approval rendering passed.

## Repeat

```sh
export PATH="/opt/homebrew/bin:$PATH"
export RUSTC_WRAPPER=
cargo check --workspace
cargo clippy --workspace -- -D warnings
cargo test --workspace
cargo test -p rushdino-server --test it system_learning::
swift test --package-path macos
./scripts/build-and-run.sh smoke
```

Homebrew is needed by this machine's existing `git-secrets` fixture hook. The empty wrapper avoids the local sccache daemon restriction. All runtime tests use disposable homes.

After building the native bundle, regenerate the system page and evidence screenshots:

```sh
RUSHDINO_SKIP_RUST=1 RUSHDINO_LEARNING_ARTIFACT="$PWD/target/tmp/system_learning.json" ./scripts/build-and-run.sh smoke
```

The render path exits before starting a server and writes PNGs beside the JSON. Project rendering uses the same command with `project_learning.json`. Later E2E runs generate new IDs, so copy the JSON and matching screenshots together when refreshing stored artifacts.
