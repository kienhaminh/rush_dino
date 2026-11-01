//! A confined `codex app-server` worker: launch under Seatbelt, JSON-RPC client and isolated config.
mod client;
mod config;
mod process;

pub(crate) use client::{Client, Dialect};
pub(crate) use config::{features_json, protected_homes, Features};
pub(crate) use process::{launch, AppServer, Launch};
