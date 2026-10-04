# PR integration verification

Verified 2026-09-29 on `feat/backpass-learning`, integrated with `dev` at `87bdd51f6ba7133810fb10d1e85cb95196636807`. These results supersede historical stage counts in the earlier manifests.

| Check | Result |
| --- | --- |
| `cargo check --workspace` | Passed |
| `cargo clippy --workspace -- -D warnings` | Passed |
| `cargo test --workspace` | 567 passed, 0 failed, 2 ignored |
| `swift test --package-path macos` | 107 passed, 0 failed |
| `./scripts/build-and-run.sh smoke` | Passed with freshly rebuilt server/supervisor and native app |
| `git diff --check` | Passed |

Rust commands used Homebrew on PATH and `RUSTC_WRAPPER=`. Native smoke used a disposable runtime home; its final rerun used `RUSHDINO_SKIP_RUST=1` with the freshly built unchanged Rust binaries. Swift emits an existing actor-isolation warning in the upstream command approval smoke helper; it does not fail the current language mode. The two ignored Rust tests require live external integrations.

The first native smoke found that the fresh-runtime Herd check ran after Project PM creation. It now runs before Project creation, retaining the original empty-before/after assertions. The initial PM test used a fixed inference count that included PM runtime calls; the final passing test compares before/after counts around excluded evidence instead.

## Repeatable evidence

- [Project PM runtime and both Learning reports](project-pm/runtime-report.json): a real signed `POST /api/runs` from Main executes through the assigned PM, then appears in Project and system reviews with matching Main conversation, Project and agent IDs.
- [Native smoke output](project-pm/native-smoke.txt): signed API, Project PM routing, system/Project Learning, retention settings, cleanup statistics, refresh recovery and the remaining app smoke scenarios.
- `crates/server/tests/it/project_learning.rs`: additionally rejects forged Project, agent, Main-origin and foreign-assignment attribution without invoking review inference.
- `crates/server/tests/it/system_learning.rs`: validates evidence, corpus budgets and approval/revocation through real Main Epochs.
- `crates/server/tests/it/epoch_retention.rs`: validates reference protection, saved settings, manual statistics, persistence and rollback.

Repeat commands are in the [artifact index](README.md#repeat). Focused HTTP runs emit fresh JSON under `target/tmp/`; fixture IDs vary per run. Tests use a mock provider and establish behavior/provenance, not a measured improvement in real-model quality. CI currently triggers on `main`, so these are local verification results for the PR targeting `dev`.

## Local log SHA-256

- `check`: `0ad11e8c16b0ac8b83955c014ba29fe4604a02c060f77bc9a39cc5c0287737ac`
- `clippy`: `5daaeb04cba20096d33fbf1c983a1b029f405dac197071e210291d149ea54d51`
- `workspace tests`: `011553af7d2c9ec03deb8ac106f69f27609abe2fdad5e51ece5aace12246fce3`
- `Swift tests`: `efe498a10b6d16ecc60e8507f4bee241b8c6b6d6b802fc2c3aaa24e1898d5db8`
- `native smoke`: `0653313edcba7719ece8fe37b022ae8b36129e3149776f690d89ef3bb9986036`
