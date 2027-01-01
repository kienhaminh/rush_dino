//! Tunable bounds for the pure-Rust Intelligent UI engine.

/// Maximum UTF-8 byte length accepted for one UI program source block.
pub(crate) const MAX_SOURCE_BYTES: usize = 65_536;

/// Maximum rendered Virtual Native Tree nodes emitted by one render pass.
pub(crate) const MAX_NODES: usize = 256;

/// Maximum JSX nesting depth accepted by the parser and renderer.
pub(crate) const MAX_DEPTH: usize = 24;

/// Maximum expression/statement evaluation steps per render or event dispatch.
/// Prevents runaway recursion or oversized array loops from freezing the UI thread.
pub(crate) const MAX_EVAL_STEPS: usize = 25_000;

/// Maximum nested function/closure call depth to prevent Rust stack overflow.
pub(crate) const MAX_CALL_DEPTH: usize = 64;

/// Maximum `useState` hooks allocated per UI program instance.
pub(crate) const MAX_HOOKS: usize = 64;

/// Maximum host actions (`send`, `copy`, `open`) emitted by one event dispatch.
pub(crate) const MAX_ACTIONS_PER_EVENT: usize = 8;
