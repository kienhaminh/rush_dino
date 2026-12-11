//! `rushdino connect-code` and `rushdino devices`: one-time codes for adding a desktop, and the
//! desktops registered with their own key.
use std::process::Command;

use clap::{Args, Subcommand};
use colored::Colorize;
use rushdino_common::{connect_code::ConnectCode, Result};
use serde_json::{json, Value};

#[derive(Args, Debug)]
pub struct ConnectCodeArgs {
    /// Public address to embed in the code (defaults to the remote listener address, then Tailscale)
    #[arg(long)]
    pub url: Option<String>,
    /// Output raw JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct DevicesArgs {
    #[command(subcommand)]
    pub action: DevicesCommand,
}

#[derive(Subcommand, Debug)]
pub enum DevicesCommand {
    /// List the desktops registered with this server
    List {
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Rename a registered desktop
    Rename {
        /// Device id (dev_…), from `rushdino devices list`
        id: String,
        /// New name
        name: String,
    },
    /// Revoke a desktop's key: it can no longer reach this server
    Revoke {
        /// Device id (dev_…), from `rushdino devices list`
        id: String,
        /// Skip the confirmation
        #[arg(long)]
        yes: bool,
    },
}

pub async fn connect_code(args: ConnectCodeArgs) -> Result<()> {
    let client = super::client()?;
    let made = client.post("/api/devices/connect-codes", json!({})).await?;
    let token = made["token"].as_str().unwrap_or_default().to_owned();
    let minutes = made["expiresInSecs"].as_u64().unwrap_or(900) / 60;
    // The server's remote port: its address and the pin of the certificate it made itself.
    let remote_url = made["url"].as_str().map(str::to_owned);
    let remote_pin = made["certSha256"].as_str().map(str::to_owned);
    let url = args
        .url
        .map(|url| url.trim().trim_end_matches('/').to_owned())
        .or_else(|| remote_url.clone())
        .or_else(tailnet_url);
    let cert_sha256 = remote_pin.filter(|_| {
        url.as_deref()
            .zip(remote_url.as_deref())
            .is_some_and(|(url, remote)| same_port(url, remote))
    });
    let code = ConnectCode {
        url: url.clone(),
        token,
        cert_sha256: cert_sha256.clone(),
    };
    let encoded = code.encode();
    if args.json {
        return super::print_json(&json!({
            "code": encoded,
            "url": url,
            "token": code.token,
            "certSha256": cert_sha256,
            "expiresInSecs": made["expiresInSecs"],
        }));
    }
    println!(
        "{}",
        format!("Connect code (works once, for {minutes} minutes):").bold()
    );
    println!("\n  {}\n", encoded.yellow().bold());
    println!("In RushDino Desktop: Add server, then paste this code.");
    if url.is_none() {
        println!(
            "{} This server has no remote port and this machine no tailnet name, so the desktop \
             will also ask for the server's address (pass --url https://… here, or open the \
             remote port with `rushdino init --remote`).",
            "!".yellow()
        );
    }
    println!("A newer code replaces this one if it is still unused.");
    Ok(())
}

/// Whether `url` reaches the same HTTPS port as the remote port's `remote` address, so the
/// certificate pin applies: the pin covers the certificate, whatever name reaches it.
fn same_port(url: &str, remote: &str) -> bool {
    let (Ok(url), Ok(remote)) = (reqwest::Url::parse(url), reqwest::Url::parse(remote)) else {
        return false;
    };
    url.scheme() == "https"
        && remote.scheme() == "https"
        && url.port_or_known_default() == remote.port_or_known_default()
}

/// `https://<this machine's MagicDNS name>` when Tailscale is up here.
fn tailnet_url() -> Option<String> {
    let output = Command::new("tailscale")
        .args(["status", "--json", "--peers=false"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let status: Value = serde_json::from_slice(&output.stdout).ok()?;
    let name = status["Self"]["DNSName"]
        .as_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    (!name.is_empty()).then(|| format!("https://{name}"))
}

pub async fn run(args: DevicesArgs) -> Result<()> {
    let client = super::client()?;
    match args.action {
        DevicesCommand::List { json: raw } => {
            let value = client.get("/api/devices").await?;
            if raw {
                return super::print_json(&value);
            }
            let devices = value["devices"].as_array().cloned().unwrap_or_default();
            if devices.is_empty() {
                println!("No desktops are registered yet. Run `rushdino connect-code` to add one.");
                return Ok(());
            }
            println!("{}", "Registered desktops:".bold());
            for device in devices {
                let id = device["id"].as_str().unwrap_or("-");
                let name = device["name"].as_str().unwrap_or("-");
                let state = if device["revokedAt"].is_i64() {
                    "revoked".red().to_string()
                } else {
                    match device["lastSeenAt"].as_i64() {
                        Some(seen) => format!("last seen {}", when(seen)),
                        None => "never seen".dimmed().to_string(),
                    }
                };
                println!("  {}  {}  ({state})", id.dimmed(), name.bold());
            }
        }
        DevicesCommand::Rename { id, name } => {
            let path = format!("/api/devices/{}", super::segment(&id));
            let device = client.patch(&path, json!({ "name": name })).await?;
            println!(
                "{} Renamed {} to {}",
                "✔".green(),
                id,
                device["name"].as_str().unwrap_or(&name).bold()
            );
        }
        DevicesCommand::Revoke { id, yes } => {
            super::confirm_destructive(
                &format!("Revoke {id}? That desktop will have to be connected again."),
                yes,
            )?;
            let path = format!("/api/devices/{}/revoke", super::segment(&id));
            let device = client.post(&path, json!({})).await?;
            println!(
                "{} Revoked {}",
                "✔".green(),
                device["name"].as_str().unwrap_or(&id).bold()
            );
        }
    }
    Ok(())
}

fn when(unix_secs: i64) -> String {
    chrono::DateTime::from_timestamp(unix_secs, 0)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| unix_secs.to_string())
}

#[cfg(test)]
mod tests {
    use super::same_port;

    #[test]
    fn the_pin_goes_with_any_name_of_the_remote_port_only() {
        let remote = "https://203.0.113.7:28843";
        assert!(same_port(remote, remote));
        assert!(same_port("https://rushdino.example.com:28843", remote));
        // A tailnet name or a proxy on 443 serves another certificate.
        assert!(!same_port("https://rushdino.tail1234.ts.net", remote));
        assert!(!same_port("http://203.0.113.7:28843", remote));
        assert!(same_port("https://a.example", "https://b.example"));
    }
}
