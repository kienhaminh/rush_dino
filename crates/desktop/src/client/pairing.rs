use std::sync::OnceLock;
use std::time::Duration;

use rand::RngCore;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const PAIRING_HTTP_TIMEOUT: Duration = Duration::from_secs(5);

fn shared_pairing_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .build()
            .expect("failed to build shared pairing HTTP client")
    })
}

#[derive(Debug, Clone)]
pub struct ActivePairing {
    pub base_url: String,
    pub request_id: String,
    pub code: String,
    pub expires_in_secs: u64,
    request_secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingPollResult {
    Pending,
    Denied,
    ExpiredOrUnauthorized,
    Approved {
        api_secret: String,
        server_name: String,
        version: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartPairBody<'a> {
    device_name: &'a str,
    challenge_hash: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartPairResponse {
    request_id: String,
    code: String,
    expires_in_secs: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompletePairBody<'a> {
    request_id: &'a str,
    request_secret: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompletePairResponse {
    status: String,
    #[serde(default)]
    api_secret: Option<String>,
    #[serde(default)]
    server_name: Option<String>,
    #[serde(default)]
    version: Option<String>,
}

/// Generates an in-memory `request_secret` and its SHA-256 hex digest (`challenge_hash`).
pub fn generate_challenge() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let request_secret = hex::encode(bytes);
    let challenge_hash = hex::encode(Sha256::digest(request_secret.as_bytes()));
    (request_secret, challenge_hash)
}

pub fn default_device_name_from_env() -> Option<String> {
    ["HOSTNAME", "COMPUTERNAME"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .map(|val| val.trim().to_owned())
                .filter(|val| !val.is_empty())
        })
        .map(|name| name.chars().take(64).collect())
}

pub fn default_device_name() -> String {
    let from_env = default_device_name_from_env();

    #[cfg(target_os = "macos")]
    let resolved = from_env.or_else(|| {
        std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    });

    #[cfg(not(target_os = "macos"))]
    let resolved = from_env;

    let name = resolved.unwrap_or_else(|| "RushDino Desktop".to_owned());
    name.chars().take(64).collect()
}

/// Verifies `/healthz` reachability and initiates a challenge-bound pairing request.
pub async fn start_pairing(base_url: &str, device_name: &str) -> Result<ActivePairing, String> {
    let base_url = base_url.trim_end_matches('/').to_owned();
    let client = shared_pairing_client();

    let health_resp = client
        .get(format!("{base_url}/healthz"))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|err| format_connection_error(&base_url, &err.to_string()))?;

    if health_resp.status() == StatusCode::FORBIDDEN {
        return Err(
            "Tailscale Funnel is blocked for RushDino. Connect directly over your private tailnet instead."
                .to_owned(),
        );
    }
    if !health_resp.status().is_success() {
        return Err(format!(
            "Server health check at {base_url}/healthz returned HTTP {}.",
            health_resp.status().as_u16()
        ));
    }

    let (request_secret, challenge_hash) = generate_challenge();
    let device_name = device_name.trim();
    let device_name = if device_name.is_empty() {
        "RushDino Desktop"
    } else {
        device_name
    };

    let resp = client
        .post(format!("{base_url}/api/pair/start"))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .json(&StartPairBody {
            device_name,
            challenge_hash: &challenge_hash,
        })
        .send()
        .await
        .map_err(|err| format_connection_error(&base_url, &err.to_string()))?;

    let status = resp.status();
    if status == StatusCode::FORBIDDEN {
        return Err(
            "Tailscale Funnel is blocked for RushDino. Connect directly over your private tailnet instead."
                .to_owned(),
        );
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err("Too many pairing attempts. Wait a minute and try again.".to_owned());
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(extract_server_message(&body)
            .unwrap_or_else(|| format!("Pairing request failed (HTTP {}).", status.as_u16())));
    }

    let started: StartPairResponse = resp
        .json()
        .await
        .map_err(|err| format!("Server returned an unreadable pairing response: {err}"))?;

    Ok(ActivePairing {
        base_url,
        request_id: started.request_id,
        code: started.code,
        expires_in_secs: started.expires_in_secs,
        request_secret,
    })
}

pub async fn poll_pairing(pairing: &ActivePairing) -> Result<PairingPollResult, String> {
    let client = shared_pairing_client();

    let resp = client
        .post(format!("{}/api/pair/complete", pairing.base_url))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .json(&CompletePairBody {
            request_id: &pairing.request_id,
            request_secret: &pairing.request_secret,
        })
        .send()
        .await
        .map_err(|err| format_connection_error(&pairing.base_url, &err.to_string()))?;

    match resp.status() {
        StatusCode::ACCEPTED => Ok(PairingPollResult::Pending),
        StatusCode::FORBIDDEN => Ok(PairingPollResult::Denied),
        StatusCode::UNAUTHORIZED => Ok(PairingPollResult::ExpiredOrUnauthorized),
        StatusCode::OK => {
            let body: CompletePairResponse = resp
                .json()
                .await
                .map_err(|err| format!("Unreadable pairing completion payload: {err}"))?;
            if body.status != "approved" {
                return Ok(PairingPollResult::Pending);
            }
            let api_secret = body
                .api_secret
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    "Server approved pairing without returning a credential.".to_owned()
                })?;
            Ok(PairingPollResult::Approved {
                api_secret,
                server_name: body
                    .server_name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "RushDino Server".to_owned()),
                version: body.version.unwrap_or_default(),
            })
        }
        status => {
            let body = resp.text().await.unwrap_or_default();
            Err(extract_server_message(&body)
                .unwrap_or_else(|| format!("Pairing check failed (HTTP {}).", status.as_u16())))
        }
    }
}

pub fn format_connection_error(base_url: &str, raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timestamp out of window") {
        return "System clock mismatch with the server rejected the signed request. Sync your device clock and retry.".to_owned();
    }
    if lower.contains("invalid signature") {
        return "Saved credential no longer matches this server. Switch server or pair this device again.".to_owned();
    }
    if lower.contains("funnel") {
        return "Tailscale Funnel requests are blocked. Reach the server over your private tailnet.".to_owned();
    }
    if lower.contains("dns")
        || lower.contains("connect")
        || lower.contains("timed out")
        || lower.contains("refused")
    {
        return format!(
            "Could not reach {base_url}. Make sure Tailscale is connected on both this device and the server, and RushDino is running."
        );
    }
    raw.to_owned()
}

fn extract_server_message(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .get("message")
        .or_else(|| value.get("error"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
