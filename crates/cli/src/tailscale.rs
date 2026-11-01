//! Publishes the browser workspace to the tailnet with `tailscale serve`.

use std::process::Command;

use rushdino_common::{AppError, Result};

/// This machine's MagicDNS name, without the trailing dot.
pub fn dns_name() -> Result<String> {
    let output = Command::new("tailscale")
        .args(["status", "--json"])
        .output()
        .map_err(|e| {
            AppError::Validation(format!(
                "the browser workspace is only reachable through Tailscale, and `tailscale` cannot run \
                 ({e}); install it from https://tailscale.com/download and run `tailscale up`"
            ))
        })?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "`tailscale status` failed; run `tailscale up` first: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    parse_dns_name(&output.stdout)
}

pub fn parse_dns_name(status_json: &[u8]) -> Result<String> {
    let status: serde_json::Value = serde_json::from_slice(status_json)
        .map_err(|e| AppError::Validation(format!("unreadable `tailscale status`: {e}")))?;
    status["Self"]["DNSName"]
        .as_str()
        .map(|name| name.trim_end_matches('.').to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            AppError::Validation(
                "this machine has no MagicDNS name; enable MagicDNS in the Tailscale admin console"
                    .to_owned(),
            )
        })
}

/// The `tailscale serve` arguments that proxy tailnet HTTPS to the web listener.
pub fn serve_args(port: u16) -> Vec<String> {
    vec![
        "serve".to_owned(),
        "--bg".to_owned(),
        "--https=443".to_owned(),
        format!("http://127.0.0.1:{port}"),
    ]
}

/// Runs `tailscale serve`; returns the command to run by hand when it fails.
pub fn serve(port: u16) -> std::result::Result<(), String> {
    let args = serve_args(port);
    let manual = format!("sudo tailscale {}", args.join(" "));
    match Command::new("tailscale").args(&args).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(manual),
    }
}

#[cfg(test)]
#[path = "tailscale_tests.rs"]
mod tests;
