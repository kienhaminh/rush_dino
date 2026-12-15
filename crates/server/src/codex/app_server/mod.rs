//! A confined `codex app-server` worker: launch under Seatbelt, JSON-RPC client and isolated config.
mod client;
mod config;
mod process;

pub(crate) use client::{Client, Dialect, HandshakeStage};
pub(crate) use config::{codex_features, features_json, Features};
pub(crate) use process::{launch, AppServer, Launch};
