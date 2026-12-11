//! Finds RushDino servers on the tailnet: asks the local Tailscale for this computer and its
//! online peers, then reads `https://<name>/healthz` on each (what `rushdino init --remote
//! --tailnet` and the container serve) and keeps the ones that answer as RushDino.

use std::time::Duration;

use serde_json::Value;

use crate::models::HealthResponse;

const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// Peers probed at most, so a large tailnet doesn't fan out without bound.
const MAX_PROBES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundServer {
    pub url: String,
    pub name: String,
}

/// A tailnet host worth probing: its HTTPS address and a name to show if it doesn't send one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailnetHost {
    pub url: String,
    pub host_name: String,
}

pub async fn find_tailnet_servers() -> Result<Vec<FoundServer>, String> {
    let status = tailscale_status().await?;
    if status.get("BackendState").and_then(Value::as_str) != Some("Running") {
        return Err(
            "Tailscale is not connected on this computer. Connect it, then look again.".to_owned(),
        );
    }
    let client = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .build()
        .map_err(|err| err.to_string())?;
    let probes = tailnet_hosts(&status).into_iter().map(|host| {
        let client = client.clone();
        async move {
            let health: HealthResponse = client
                .get(format!("{}/healthz", host.url))
                .send()
                .await
                .ok()?
                .json()
                .await
                .ok()?;
            (health.service.as_deref() == Some("rushdino")).then(|| FoundServer {
                name: health
                    .server_name
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or(host.host_name),
                url: host.url,
            })
        }
    });
    Ok(futures::future::join_all(probes)
        .await
        .into_iter()
        .flatten()
        .collect())
}

/// This computer and its online peers, by MagicDNS name.
pub fn tailnet_hosts(status: &Value) -> Vec<TailnetHost> {
    let this_computer = status.get("Self").into_iter();
    let peers = status
        .get("Peer")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|peers| peers.values())
        .filter(|peer| peer.get("Online").and_then(Value::as_bool) == Some(true));
    let mut hosts: Vec<TailnetHost> = this_computer
        .chain(peers)
        .filter_map(|node| {
            let dns = node.get("DNSName")?.as_str()?.trim_end_matches('.');
            if dns.is_empty() {
                return None;
            }
            let host_name = node
                .get("HostName")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or(dns)
                .to_owned();
            Some(TailnetHost {
                url: format!("https://{dns}"),
                host_name,
            })
        })
        .collect();
    hosts.dedup_by(|a, b| a.url == b.url);
    hosts.truncate(MAX_PROBES);
    hosts
}

/// Where the Tailscale CLI may be: on PATH, or where the macOS and Windows apps keep it.
fn tailscale_candidates() -> Vec<String> {
    let mut candidates = vec!["tailscale".to_owned()];
    if cfg!(target_os = "macos") {
        candidates.push("/Applications/Tailscale.app/Contents/MacOS/Tailscale".to_owned());
    }
    if cfg!(windows) {
        candidates.push(r"C:\Program Files\Tailscale\tailscale.exe".to_owned());
    }
    candidates
}

/// Whether Tailscale is installed here, so looking on the tailnet can find anything. Tailscale
/// is optional: servers are reached at their own address too.
pub fn tailscale_installed() -> bool {
    let on_path = |name: &str| {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path)
                .any(|dir| dir.join(name).is_file() || dir.join(format!("{name}.exe")).is_file())
        })
    };
    tailscale_candidates().iter().any(|candidate| {
        if candidate.contains(['/', '\\']) {
            std::path::Path::new(candidate).is_file()
        } else {
            on_path(candidate)
        }
    })
}

/// `tailscale status --json`, from PATH or where the macOS and Windows apps keep the CLI.
async fn tailscale_status() -> Result<Value, String> {
    for program in tailscale_candidates() {
        let mut cmd = tokio::process::Command::new(&program);
        cmd.args(["status", "--json"]).kill_on_drop(true);
        #[cfg(windows)]
        {
            // CREATE_NO_WINDOW: no console flashes up.
            cmd.creation_flags(0x0800_0000);
        }
        let Ok(Ok(output)) = tokio::time::timeout(STATUS_TIMEOUT, cmd.output()).await else {
            continue;
        };
        if let Ok(status) = serde_json::from_slice::<Value>(&output.stdout) {
            return Ok(status);
        }
    }
    Err("Tailscale is not installed or not running on this computer.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_this_computer_and_online_peers() {
        let status = serde_json::json!({
            "BackendState": "Running",
            "Self": { "DNSName": "studio.tail1234.ts.net.", "HostName": "studio" },
            "Peer": {
                "a": { "DNSName": "rushdino.tail1234.ts.net.", "HostName": "rushdino", "Online": true },
                "b": { "DNSName": "phone.tail1234.ts.net.", "HostName": "phone", "Online": false },
                "c": { "DNSName": "", "HostName": "shared", "Online": true }
            }
        });
        assert_eq!(
            tailnet_hosts(&status),
            vec![
                TailnetHost {
                    url: "https://studio.tail1234.ts.net".to_owned(),
                    host_name: "studio".to_owned()
                },
                TailnetHost {
                    url: "https://rushdino.tail1234.ts.net".to_owned(),
                    host_name: "rushdino".to_owned()
                },
            ]
        );
        assert!(tailnet_hosts(&serde_json::json!({})).is_empty());
    }
}
