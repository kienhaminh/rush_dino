#!/usr/bin/env bash
# Run from the target workspace so Cargo picks up its toolchain and clippy.toml.
exec cargo clippy "$@" -- \
  -D warnings \
  -D unsafe_op_in_unsafe_fn \
  -D clippy::undocumented_unsafe_blocks \
  -D clippy::panic_in_result_fn \
  -D clippy::dbg_macro \
  -D clippy::todo
