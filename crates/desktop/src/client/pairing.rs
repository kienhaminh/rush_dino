use std::time::Duration;

use ed25519_dalek::SigningKey;
use rand::RngCore;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::client::api::ApiError;
use crate::client::backend::check_server_compat;
use crate::client::credential::{
    Credential, new_device_key, public_key_text, registration_signature,
};
use crate::client::tls;
use crate::models::HealthResponse;

const PAIRING_HTTP_TIMEOUT: Duration = Duration::from_secs(5);

/// The client for pairing requests to `base_url`: held to its certificate pin when it has one.
fn pairing_client(base_url: &str) -> Client {
    crate::client::tls::client_for(base_url)
}

#[derive(Debug, Clone)]
pub struct ActivePairing {
    pub base_url: String,
    pub request_id: String,
    pub code: String,
    pub expires_in_secs: u64,
    request_secret: String,
    /// The key the server registers once the code is approved; `None` for a server from before
    /// device keys, which hands out the operator secret instead.
    device_key: Option<Box<SigningKey>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingPollResult {
    Pending,
    Denied,
    ExpiredOrUnauthorized,
    Approved(ConnectedServer),
}

/// A server that accepted this desktop: how to sign requests to it, its name, and the pin of
/// the certificate it serves when it made that certificate itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedServer {
    pub credential: Credential,
    pub server_name: String,
    pub version: String,
    pub cert_sha256: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartPairBody<'a> {
    device_name: &'a str,
    challenge_hash: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    public_key: Option<String>,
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
    device_id: Option<String>,
    /// Sent only by servers from before device keys.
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

/// Reads `/healthz` before anything is signed, and refuses a server that needs a newer desktop.
pub async fn check_health(base_url: &str) -> Result<HealthResponse, String> {
    let resp = pairing_client(base_url)
        .get(format!("{base_url}/healthz"))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|err| format_connection_error(base_url, &tls::error_text(&err)))?;

    if resp.status() == StatusCode::FORBIDDEN {
        return Err(ACCESS_DENIED.to_owned());
    }
    if !resp.status().is_success() {
        return Err(format!(
            "Server health check at {base_url}/healthz returned HTTP {}.",
            resp.status().as_u16()
        ));
    }
    let health: HealthResponse = resp
        .json()
        .await
        .map_err(|_| format!("{base_url} answered, but it is not a RushDino server."))?;
    check_server_compat(&health, false)?;
    Ok(health)
}

pub(super) const ACCESS_DENIED: &str =
    "Access denied (HTTP 403). Check the server address and access settings.";

/// The server answers a wrong, used and expired code alike, so a guess learns nothing.
pub const CODE_REFUSED: &str = "This connect code can't be used.";
const NEEDS_CODE: &str = "This server requires a connect code. Choose Remote server, run rushdino connect-code on the server and paste the code into Connect code.";

fn clean_device_name(device_name: &str) -> &str {
    let device_name = device_name.trim();
    if device_name.is_empty() {
        "RushDino Desktop"
    } else {
        device_name
    }
}

fn knows_device_keys(health: &HealthResponse) -> bool {
    health.api_version.unwrap_or(1) >= 2
}

/// Verifies `/healthz` reachability and initiates a challenge-bound pairing request.
pub async fn start_pairing(base_url: &str, device_name: &str) -> Result<ActivePairing, String> {
    let base_url = base_url.trim_end_matches('/').to_owned();
    let client = pairing_client(&base_url);
    let health = check_health(&base_url).await?;

    let (request_secret, challenge_hash) = generate_challenge();
    let device_key = knows_device_keys(&health).then(|| Box::new(new_device_key()));
    let resp = client
        .post(format!("{base_url}/api/pair/start"))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .json(&StartPairBody {
            device_name: clean_device_name(device_name),
            challenge_hash: &challenge_hash,
            public_key: device_key.as_deref().map(public_key_text),
        })
        .send()
        .await
        .map_err(|err| format_connection_error(&base_url, &tls::error_text(&err)))?;

    let status = resp.status();
    if status == StatusCode::FORBIDDEN {
        let body = resp.text().await.unwrap_or_default();
        if body.contains("pairing_needs_code") {
            return Err(NEEDS_CODE.to_owned());
        }
        return Err(ACCESS_DENIED.to_owned());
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
        device_key,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RegisterWithCodeBody<'a> {
    connect_code: &'a str,
    device_name: &'a str,
    public_key: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegisteredResponse {
    device_id: String,
    #[serde(default)]
    server_name: Option<String>,
    #[serde(default)]
    version: Option<String>,
}

impl RegisteredResponse {
    fn into_connected(self, key: SigningKey, cert_sha256: Option<String>) -> ConnectedServer {
        ConnectedServer {
            credential: Credential::Device {
                device_id: self.device_id,
                key: Box::new(key),
            },
            server_name: server_name_or_default(self.server_name),
            version: self.version.unwrap_or_default(),
            cert_sha256,
        }
    }
}

fn server_name_or_default(name: Option<String>) -> String {
    name.filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "RushDino Server".to_owned())
}

/// Trades a one-time connect code `token` for registering a new key for this desktop. With
/// `cert_sha256` (from the code) the server is reached only over the certificate with that pin,
/// checked before the token is sent; without it, over a certificate a public CA signed.
pub async fn connect_with_code(
    base_url: &str,
    token: &str,
    cert_sha256: Option<&str>,
    device_name: &str,
) -> Result<ConnectedServer, String> {
    connect_with_device_key(base_url, token, cert_sha256, device_name, new_device_key()).await
}

pub(crate) async fn connect_with_device_key(
    base_url: &str,
    token: &str,
    cert_sha256: Option<&str>,
    device_name: &str,
    key: SigningKey,
) -> Result<ConnectedServer, String> {
    let base_url = base_url.trim_end_matches('/').to_owned();
    let previous = tls::pin_for(&base_url);
    tls::remember(&base_url, cert_sha256);
    let result = register_with_code(&base_url, token, device_name, key).await;
    match result {
        Ok(registered) => Ok(registered.into_connected_with(tls::pin_for(&base_url))),
        Err(error) => {
            // A failed attempt leaves the address as it was.
            tls::remember(&base_url, previous.as_deref());
            Err(error)
        }
    }
}

/// What registering returned, before the pin is attached.
struct Registered {
    response: RegisteredResponse,
    key: SigningKey,
}

impl Registered {
    fn into_connected_with(self, cert_sha256: Option<String>) -> ConnectedServer {
        self.response.into_connected(self.key, cert_sha256)
    }
}

async fn register_with_code(
    base_url: &str,
    token: &str,
    device_name: &str,
    key: SigningKey,
) -> Result<Registered, String> {
    let health = check_health(base_url).await?;
    if !knows_device_keys(&health) {
        return Err("This server runs an older RushDino without connect codes. Update RushDino on the server (rushdino upgrade), or leave the code empty to pair with a 6-character code.".to_owned());
    }

    let resp = pairing_client(base_url)
        .post(format!("{base_url}/api/devices/register"))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .json(&RegisterWithCodeBody {
            connect_code: token,
            device_name: clean_device_name(device_name),
            public_key: public_key_text(&key),
            signature: registration_signature(&key, token),
        })
        .send()
        .await
        .map_err(|err| format_connection_error(base_url, &tls::error_text(&err)))?;

    let status = resp.status();
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err("Too many connect attempts. Wait a minute and try again.".to_owned());
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        if ApiError::parse_error_code(body.as_bytes()).as_deref() == Some("connect_code_invalid") {
            return Err(CODE_REFUSED.to_owned());
        }
        return Err(extract_server_message(&body)
            .unwrap_or_else(|| format!("Connecting failed (HTTP {}).", status.as_u16())));
    }
    let response: RegisteredResponse = resp
        .json()
        .await
        .map_err(|err| format!("Server returned an unreadable answer: {err}"))?;
    Ok(Registered { response, key })
}

/// Moves a desktop that still signs with the operator secret to a key of its own: one request
/// signed with the secret registers the new key (`POST /api/devices`).
pub async fn register_device_key(
    base_url: &str,
    operator: &Credential,
    device_name: &str,
) -> Result<Credential, String> {
    const PATH: &str = "/api/devices";
    let key = new_device_key();
    let body = serde_json::to_vec(&serde_json::json!({
        "name": clean_device_name(device_name),
        "publicKey": public_key_text(&key),
    }))
    .map_err(|err| err.to_string())?;
    let resp = pairing_client(base_url)
        .post(format!("{}{PATH}", base_url.trim_end_matches('/')))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .header(
            reqwest::header::AUTHORIZATION,
            operator.authorization("POST", PATH, &body),
        )
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|err| format_connection_error(base_url, &tls::error_text(&err)))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(extract_server_message(&body).unwrap_or_else(|| {
            format!("Registering this device failed (HTTP {}).", status.as_u16())
        }));
    }
    let registered: RegisteredResponse = resp
        .json()
        .await
        .map_err(|err| format!("Server returned an unreadable answer: {err}"))?;
    Ok(registered.into_connected(key, None).credential)
}

pub async fn poll_pairing(pairing: &ActivePairing) -> Result<PairingPollResult, String> {
    let client = pairing_client(&pairing.base_url);

    let resp = client
        .post(format!("{}/api/pair/complete", pairing.base_url))
        .timeout(PAIRING_HTTP_TIMEOUT)
        .json(&CompletePairBody {
            request_id: &pairing.request_id,
            request_secret: &pairing.request_secret,
        })
        .send()
        .await
        .map_err(|err| format_connection_error(&pairing.base_url, &tls::error_text(&err)))?;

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
            let credential = match (&pairing.device_key, body.device_id, body.api_secret) {
                (Some(key), Some(device_id), _) if !device_id.trim().is_empty() => {
                    Credential::Device {
                        device_id,
                        key: key.clone(),
                    }
                }
                (None, _, Some(secret)) if !secret.trim().is_empty() => {
                    Credential::operator_hex(&secret)?
                }
                _ => {
                    return Err(
                        "Server approved pairing without registering this device.".to_owned()
                    );
                }
            };
            Ok(PairingPollResult::Approved(ConnectedServer {
                credential,
                server_name: server_name_or_default(body.server_name),
                version: body.version.unwrap_or_default(),
                cert_sha256: tls::pin_for(&pairing.base_url),
            }))
        }
        status => {
            let body = resp.text().await.unwrap_or_default();
            Err(extract_server_message(&body)
                .unwrap_or_else(|| format!("Pairing check failed (HTTP {}).", status.as_u16())))
        }
    }
}

pub fn format_connection_error(base_url: &str, raw: &str) -> String {
    if tls::is_certificate_changed(raw) {
        return format!(
            "{base_url} answered with a different certificate than the one this desktop trusts, so nothing was sent. The server may have made a new certificate, or someone may be in between. On the server, run rushdino connect-code and connect again with the new code."
        );
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timestamp out of window") {
        return "System clock mismatch with the server rejected the signed request. Sync your device clock and retry.".to_owned();
    }
    if lower.contains("device_unknown") || lower.contains("device_revoked") {
        return "This device was removed from the server. Remove the server here, then connect again with a new connect code.".to_owned();
    }
    if lower.contains("operator_secret_local_only") {
        return NEEDS_CODE.to_owned();
    }
    if lower.contains("invalid signature") {
        return "Saved credential no longer matches this server. Switch server or pair this device again.".to_owned();
    }
    if lower.contains("dns")
        || lower.contains("connect")
        || lower.contains("timed out")
        || lower.contains("refused")
    {
        return format!(
            "Could not reach {base_url}. Check the address and make sure RushDino is running and its port is open."
        );
    }
    raw.to_owned()
}

/// The server's sentence from an error body, without its code in front.
fn extract_server_message(body: &str) -> Option<String> {
    if ApiError::parse_error_code(body.as_bytes()).as_deref() == Some("operator_secret_local_only")
    {
        return Some(NEEDS_CODE.to_owned());
    }
    ApiError::parse_error_message(body.as_bytes())
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
