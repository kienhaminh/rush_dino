use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SERVERS_PATH_ENV: &str = "RUSHDINO_DESKTOP_SERVERS_PATH";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerKind {
    Local,
    Remote,
}

/// Non-secret connection metadata for a RushDino server.
/// Operator credentials (`api_secret`) are stored separately in the desktop credential store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfile {
    pub id: String,
    pub name: String,
    pub kind: ServerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_connected_at: Option<String>,
    /// The pin of the certificate a server made itself (from its connect code): `api_url` is
    /// reached only over that certificate (`client::tls`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_sha256: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedServers {
    /// Non-secret identity of the local data directory approved for this profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_home_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
    #[serde(default)]
    pub profiles: Vec<ServerProfile>,
}

impl SavedServers {
    pub fn active_profile(&self) -> Option<&ServerProfile> {
        let id = self.active_profile_id.as_deref()?;
        self.profiles.iter().find(|p| p.id == id)
    }

    /// A previous local approval applies only to its recorded endpoint and data directory.
    pub fn local_is_confirmed(&self, profile: &ServerProfile, current_home: Option<&str>) -> bool {
        profile.kind == ServerKind::Local
            && profile.api_url.is_some()
            && current_home.is_some()
            && self.local_home_id.as_deref() == current_home
    }

    /// Holds every saved remote address to the certificate pin it was saved with.
    pub fn remember_pins(&self) {
        for profile in &self.profiles {
            if let (ServerKind::Remote, Some(url)) = (profile.kind, profile.api_url.as_deref()) {
                crate::client::tls::remember(url, profile.cert_sha256.as_deref());
            }
        }
    }

    pub fn upsert_remote(
        &mut self,
        name: String,
        api_url: String,
        cert_sha256: Option<String>,
    ) -> ServerProfile {
        let trimmed_name = name.trim();
        let display_name = if trimmed_name.is_empty() {
            default_remote_name(&api_url)
        } else {
            trimmed_name.to_owned()
        };
        let now = chrono::Utc::now().to_rfc3339();

        if let Some(existing) = self
            .profiles
            .iter_mut()
            .find(|p| p.kind == ServerKind::Remote && p.api_url.as_deref() == Some(&api_url))
        {
            existing.name = display_name;
            existing.last_connected_at = Some(now);
            existing.cert_sha256 = cert_sha256;
            let out = existing.clone();
            self.active_profile_id = Some(out.id.clone());
            return out;
        }

        let profile = ServerProfile {
            id: format!("remote-{}", uuid::Uuid::new_v4().simple()),
            name: display_name,
            kind: ServerKind::Remote,
            api_url: Some(api_url),
            last_connected_at: Some(now),
            cert_sha256,
        };
        self.active_profile_id = Some(profile.id.clone());
        self.profiles.push(profile.clone());
        profile
    }

    pub fn ensure_local_at(&mut self, api_url: Option<String>) -> ServerProfile {
        let now = chrono::Utc::now().to_rfc3339();
        if let Some(existing) = self
            .profiles
            .iter_mut()
            .find(|p| p.kind == ServerKind::Local)
        {
            existing.last_connected_at = Some(now);
            if api_url.is_some() {
                existing.api_url = api_url;
            }
            let out = existing.clone();
            self.active_profile_id = Some(out.id.clone());
            return out;
        }

        let profile = ServerProfile {
            id: "local".to_owned(),
            name: "This computer".to_owned(),
            kind: ServerKind::Local,
            api_url,
            last_connected_at: Some(now),
            cert_sha256: None,
        };
        self.active_profile_id = Some(profile.id.clone());
        self.profiles.push(profile.clone());
        profile
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        if self.profiles.len() == before {
            return false;
        }
        if self.active_profile_id.as_deref() == Some(id) {
            self.active_profile_id = self.profiles.first().map(|p| p.id.clone());
        }
        true
    }
}

pub fn servers_file_path() -> PathBuf {
    let path = std::env::var(SERVERS_PATH_ENV).ok();
    servers_file_path_from(path.as_deref(), dirs::config_dir)
}

fn servers_file_path_from(path: Option<&str>, config_dir: fn() -> Option<PathBuf>) -> PathBuf {
    if let Some(path) = path.filter(|p| !p.trim().is_empty()) {
        return PathBuf::from(path);
    }
    config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rushdino-desktop")
        .join("servers.json")
}

fn starts_with_loopback(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["localhost", "127.0.0.1", "[::1]"].iter().any(|prefix| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
    })
}

fn with_default_scheme(address: &str) -> String {
    if address.contains("://") {
        address.to_owned()
    } else if starts_with_loopback(address) {
        format!("http://{address}")
    } else {
        format!("https://{address}")
    }
}

pub fn load_saved_servers() -> SavedServers {
    load_saved_servers_from(&servers_file_path())
}

pub fn load_saved_servers_from(path: &Path) -> SavedServers {
    let Ok(raw) = fs::read_to_string(path) else {
        return SavedServers::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_saved_servers(servers: &SavedServers) -> anyhow::Result<()> {
    save_saved_servers_to(&servers_file_path(), servers)
}

pub fn save_saved_servers_to(path: &Path, servers: &SavedServers) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let json = serde_json::to_string_pretty(servers)?;
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Validates and normalizes a server address.
///
/// Bare remote hostnames default to `https://`; `http://` is permitted only for loopback hosts
/// (`localhost`, `127.0.0.1`, `[::1]`) so local dev/testing works without TLS. A remote server
/// serves HTTPS itself on its remote port or through its host's proxy.
pub fn normalize_server_url(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Enter a server address.");
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Server address cannot contain spaces.");
    }

    let candidate = with_default_scheme(trimmed);

    let (scheme, rest) = candidate
        .split_once("://")
        .ok_or("Enter a valid server address.")?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if scheme_lower != "https" && scheme_lower != "http" {
        return Err("Server address must use https:// or http://.");
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', '\\']) {
        return Err("Enter only the host (and optional port), with no path or credentials.");
    }

    let (host, port) = split_host_port(rest)?;
    if host.is_empty() {
        return Err("Enter a valid server hostname.");
    }
    if let Some(port) = port {
        let parsed: u16 = port.parse().map_err(|_| "Enter a valid port number.")?;
        if parsed == 0 {
            return Err("Port number must be between 1 and 65535.");
        }
    }

    let host_lower = host.to_ascii_lowercase();
    let is_loopback = is_loopback_host(&host_lower);
    if scheme_lower == "http" && !is_loopback {
        return Err("Remote servers need https://. Plain http:// is allowed for localhost only.");
    }

    Ok(match port {
        Some(port) => format!("{scheme_lower}://{host_lower}:{port}"),
        None => format!("{scheme_lower}://{host_lower}"),
    })
}

pub fn is_loopback_url(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    split_host_port(authority)
        .map(|(host, _)| is_loopback_host(&host.to_ascii_lowercase()))
        .unwrap_or(false)
}

fn default_remote_name(api_url: &str) -> String {
    let host = api_url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(api_url);
    host.split('.').next().unwrap_or("Remote server").to_owned()
}

fn is_loopback_host(host_lower: &str) -> bool {
    matches!(host_lower, "localhost" | "127.0.0.1" | "[::1]")
}

fn split_host_port(authority: &str) -> Result<(&str, Option<&str>), &'static str> {
    if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err("Enter a valid IPv6 host in brackets.");
        };
        let host = &authority[..=end];
        let tail = &authority[end + 1..];
        if tail.is_empty() {
            return Ok((host, None));
        }
        let Some(port) = tail.strip_prefix(':') else {
            return Err("Enter a valid host and port.");
        };
        if port.is_empty() {
            return Err("Enter a valid port number.");
        }
        return Ok((host, Some(port)));
    }
    match authority.split_once(':') {
        Some((host, port)) => {
            if port.is_empty() || port.contains(':') {
                return Err("Enter a valid host and port.");
            }
            Ok((host, Some(port)))
        }
        None => Ok((authority, None)),
    }
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;
