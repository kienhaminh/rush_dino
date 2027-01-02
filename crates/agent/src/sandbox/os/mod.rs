//! Single OS kernel confinement boundary (`OsSandbox`).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod runner;
#[cfg(target_os = "windows")]
mod windows;

pub(crate) use runner::{OsSandbox, ShellExecRequest};
