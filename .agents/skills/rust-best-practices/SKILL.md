---
name: rust-best-practices
description: >-
  Use when writing, debugging or refactoring Rust in RushDino, including Cargo
  manifests, async tasks, GPUI, FFI and tests. For a review of existing Rust
  code or a pull request, use rust-review.
license: MIT
metadata:
  upstream: morganlinton/BeautifulRust
  revision: "355776404b0a115df476401f86e3cbe2bc9cd15d"
---

# Writing Rust in RushDino

Follow the repository [conventions and verification policy](../../../AGENTS.md).
Read the affected manifest, nearby tests and at least one caller. Identify the
observable behavior that must survive the edit. For a bug, add a test that fails
on the old behavior when practical.

## Ownership and borrowing

Prefer a single owner. Use `&str`, `&[T]` or `&Path` for reads, `&mut T` for
in-place mutation and `T` when ownership moves to the callee. An owned
result is useful when a caller will store it or move it into a task.

Before cloning to end a borrow, try a narrower scope, borrowing disjoint
fields, `Option::take`, `std::mem::take` or `std::mem::replace`. Ensure the
remaining value is valid if the operation exits early. A shared handle or
immutable snapshot can be the right clone. Check its cost and lifetime.

Keep `Drop` short and infallible. Expose a fallible close or flush operation
when callers must learn about a failure. Bind guards to a name so cleanup
happens at the intended scope boundary.

## Types, APIs and compatibility

- Represent mutually exclusive states with an enum. Prefer named options
  when a call such as `send(true, false)` obscures intent. A descriptive
  boolean field in a data transfer object can be clear enough.
- Use newtypes for IDs or units that are easy to confuse. Validate invariants
  at construction and deserialization. Use `From` for infallible conversions
  and `TryFrom` for checked ones. Check range, sign and precision before casts.
- Keep fields private when they protect invariants. Match the existing
  visibility and construction pattern for plain data. Keep `Eq`, `Ord` and
  `Hash` consistent, including the fields they ignore.
- Prefer concrete types in application code. Use generics for real variation
  and `dyn Trait` for runtime dispatch. Check object safety and downstream
  implementors before changing a shared trait.
- Trace shared types across the server, local client and Desktop. Check serde
  names, tags, defaults, missing fields and older payloads in both directions.
  `#[non_exhaustive]` affects Rust matches. Decoding unknown wire variants
  needs its own compatibility strategy.
- For a public library API, consult the [API checklist](references/rust-api-guidelines.md)
  as needed. Apply it in the context of the actual downstream users.

## Errors and panics

| Situation | Response |
| --- | --- |
| Absence is expected | `Option<T>` |
| Input, I/O or a remote operation can fail | `Result<T, E>` with useful context |
| An internal invariant is proven | Express it in the type or explain it at the assertion |

Use `?` for propagation and `if let` or `let … else` to handle absence once.
Validate lengths, indices and arithmetic before use. Release builds can abort
on panic, so recovery must work without unwinding.

A literal covered by tests or a value guarded in the same scope can justify
`unwrap`. Preserve clear invariants. Avoid mechanical swaps to `expect` or a
default that hides bad input. A poisoned lock can expose a partial update.
Only recover after validating or resetting the protected state. Otherwise
propagate failure and wake any waiters. Keep cleanup safe during unwinding.

Preserve the source error and information callers need to act. Use the crate's
existing error type and mapping conventions. Use typed errors for recoverable
branches in shared APIs. Keep credentials and private payloads out of errors,
`Debug` and tracing. Reserve stdout for the CLI output contract.

## Async, threads and GPUI

- Keep lock scopes small. Release synchronous guards and `RefCell` borrows
  before suspension or callbacks. If a task must preserve an invariant across
  an await, reason about cancellation, reentrancy and competing updates.
- When capturing a snapshot before I/O, check that it still applies before
  publishing the result. Consider a version check or a single owner receiving
  messages. Preserve intentional serialization and recovery policies.
- Check what happens to spawned work on cancellation, timeout, shutdown and
  channel closure. Bound queues and concurrency where producers can outrun
  consumers. Move blocking operations off runtime workers and the UI thread.
- Require `Send` or `Sync` where the executor or sharing contract needs it.
  Keep thread-affine GPUI state on its owning thread. Use the existing entity
  and task lifetime patterns. Follow [DESIGN_RULES.md](../../../DESIGN_RULES.md)
  for UI changes.

## Unsafe code and FFI

Prefer safe typed bindings. Keep unsafe operations small and explicit,
including inside `unsafe fn`. Immediately above each unsafe block or impl,
write `// SAFETY:` and name the specific guard, owner or API guarantee that
satisfies its preconditions. If the proof is missing, fix the boundary or
report the gap. State caller obligations under `# Safety` on unsafe APIs.

Check pointer validity, alignment, initialization, aliasing, thread affinity,
ABI and lifetime. Identify who allocates, retains and releases resources
on every path. For example, `File::from_raw_fd` assumes ownership of a valid
descriptor. Verify that no other owner will close it. Keep panics from crossing
an incompatible foreign boundary.

## Finish the change

- Keep dependency and feature changes scoped. Respect workspace versions,
  pinned dependencies and Cargo locks. Check [repository invariants](../../../crates/common/tests/integration/repo_rules.rs)
  when changing dependency boundaries, routes, storage or migrations.
- Test observable behavior, including relevant failure and cancellation paths.
  Check ordering if serialized output or users depend on it. Measure before
  optimizing allocation, batching or dispatch.
- Keep rationale beside the code. Use Rustdoc for caller-visible constraints
  and tests for behavior. Skip prose that repeats the types or control flow.
  Follow the repository rules for user-facing docs. Preserve both workspaces'
  lint policies and avoid suppressions just to lower a count.
- Use the focused checks in `AGENTS.md`. Run Desktop Cargo commands in
  `crates/desktop/`. When editing tests, include test targets in Clippy.
  `focus <crate> --lib` runs unit tests but only lints the library. The
  [CI lints](../../../scripts/clippy.sh) also apply to tests, so return an
  error from a fallible test or put assertions in a unit-returning test.
  Report checks performed and platform-specific gaps.
