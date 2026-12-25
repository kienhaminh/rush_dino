//! Per-server client-side cache for Settings and Usage data.
//!
//! Stores non-secret snapshots on disk so Settings renders immediately on open,
//! reconnect, and app restart while stale-while-revalidate fetches update in the
//! background.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::chat::ServerHost;
use crate::models::{
    CliProviderStatus, ProviderProfileSummary, SubscriptionMetrics, TaskRetentionPolicy,
};
use crate::state::ServerIdentity;

pub const SETTINGS_CACHE_PATH_ENV: &str = "RUSHDINO_DESKTOP_SETTINGS_CACHE_PATH";
const CURRENT_VERSION: u32 = 1;
const MAX_CACHED_SERVERS: usize = 8;

static MEMORY_CACHE: OnceLock<Mutex<Option<(PathBuf, SettingsCacheStore)>>> = OnceLock::new();
static WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn memory_cache() -> &'static Mutex<Option<(PathBuf, SettingsCacheStore)>> {
    MEMORY_CACHE.get_or_init(|| Mutex::new(None))
}

fn write_lock() -> &'static Mutex<()> {
    WRITE_LOCK.get_or_init(|| Mutex::new(()))
}

/// On-disk container for cached Settings data, keyed by serialized [`ServerIdentity`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsCacheStore {
    pub version: u32,
    #[serde(default)]
    pub servers: HashMap<String, CachedSettingsEntry>,
}

impl Default for SettingsCacheStore {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            servers: HashMap::new(),
        }
    }
}

/// Cached non-secret Settings and Usage responses for a single server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedSettingsEntry {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_host: Option<ServerHost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Vec<ProviderProfileSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_providers: Option<Vec<CliProviderStatus>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscriptions: Option<Vec<SubscriptionMetrics>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connectors_status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connectors_presets: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_requests: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_checkpoints: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_grants: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_status: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heartbeat_settings: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_retention: Option<TaskRetentionPolicy>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub usage_overviews: HashMap<String, Value>,
}

impl CachedSettingsEntry {
    /// Stores credentials presence flags after scrubbing any non-empty string values to `"***"`.
    pub fn set_credentials(&mut self, value: &Value) {
        self.credentials = Some(scrub_credentials_value(value));
    }
}

/// Defense-in-depth scrub ensuring raw secret strings are never written to the cache file.
/// Non-empty strings become `"***"`, empty/whitespace strings become `""`.
pub(crate) fn scrub_credentials_value(value: &Value) -> Value {
    match value {
        Value::String(s) => {
            if s.trim().is_empty() {
                Value::String(String::new())
            } else {
                Value::String("***".to_owned())
            }
        }
        Value::Array(items) => Value::Array(items.iter().map(scrub_credentials_value).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), scrub_credentials_value(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

pub fn settings_cache_file_path() -> PathBuf {
    if let Ok(path) = std::env::var(SETTINGS_CACHE_PATH_ENV)
        && !path.trim().is_empty()
    {
        return PathBuf::from(path);
    }
    super::profiles::servers_file_path().with_file_name("settings-cache.json")
}

pub(crate) fn server_cache_key(identity: &ServerIdentity) -> String {
    serde_json::to_string(identity).expect("ServerIdentity serializes")
}

pub fn load_from(path: &Path) -> SettingsCacheStore {
    let Ok(raw) = fs::read_to_string(path) else {
        return SettingsCacheStore::default();
    };
    let Ok(store) = serde_json::from_str::<SettingsCacheStore>(&raw) else {
        return SettingsCacheStore::default();
    };
    if store.version != CURRENT_VERSION {
        return SettingsCacheStore::default();
    }
    store
}

pub fn save_to(path: &Path, store: &SettingsCacheStore) -> anyhow::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut sanitized = store.clone();
    sanitized.version = CURRENT_VERSION;
    for entry in sanitized.servers.values_mut() {
        if let Some(creds) = entry.credentials.take() {
            entry.credentials = Some(scrub_credentials_value(&creds));
        }
    }

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!("settings-cache.tmp.{}.{seq}", std::process::id()));
    let json = serde_json::to_string(&sanitized)?;

    let write_res = (|| -> anyhow::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(json.as_bytes())?;
        file.flush()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

fn prune_oldest_entries(store: &mut SettingsCacheStore) {
    if store.servers.len() <= MAX_CACHED_SERVERS {
        return;
    }
    let mut keys_by_age: Vec<(String, i64)> = store
        .servers
        .iter()
        .map(|(k, v)| (k.clone(), v.updated_at_ms))
        .collect();
    keys_by_age.sort_by_key(|(_, ts)| *ts);
    let remove_count = store.servers.len().saturating_sub(MAX_CACHED_SERVERS);
    for (key, _) in keys_by_age.into_iter().take(remove_count) {
        store.servers.remove(&key);
    }
}

pub(crate) fn load_entry(identity: &ServerIdentity) -> Option<CachedSettingsEntry> {
    let path = settings_cache_file_path();
    let key = server_cache_key(identity);
    let mut guard = memory_cache().lock().unwrap_or_else(|e| e.into_inner());
    let needs_load = guard
        .as_ref()
        .is_none_or(|(loaded_path, _)| loaded_path != &path);
    if needs_load {
        let loaded = load_from(&path);
        *guard = Some((path, loaded));
    }
    guard
        .as_ref()
        .and_then(|(_, store)| store.servers.get(&key).cloned())
}

pub(crate) fn update_entry(
    identity: &ServerIdentity,
    rt: &tokio::runtime::Handle,
    mutate: impl FnOnce(&mut CachedSettingsEntry),
) {
    let path = settings_cache_file_path();
    let key = server_cache_key(identity);
    let snapshot = {
        let mut guard = memory_cache().lock().unwrap_or_else(|e| e.into_inner());
        let needs_load = guard
            .as_ref()
            .is_none_or(|(loaded_path, _)| loaded_path != &path);
        if needs_load {
            let loaded = load_from(&path);
            *guard = Some((path.clone(), loaded));
        }
        let Some((_, store)) = guard.as_mut() else {
            return;
        };
        let entry = store.servers.entry(key).or_default();
        mutate(entry);
        entry.updated_at_ms = chrono::Utc::now().timestamp_millis();
        prune_oldest_entries(store);
        store.clone()
    };

    rt.spawn_blocking(move || {
        let _guard = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Err(err) = save_to(&path, &snapshot) {
            log::warn!("Failed to persist settings cache: {err:#}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ServerKind;
    use serde_json::json;

    fn test_identity(profile_id: &str, endpoint: &str) -> ServerIdentity {
        serde_json::from_value(json!({
            "profile_id": profile_id,
            "kind": "remote",
            "endpoint": endpoint,
        }))
        .expect("ServerIdentity deserializes")
    }

    #[test]
    fn round_trip_and_server_isolation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings-cache.json");

        let server_a = server_cache_key(&test_identity("a", "https://a.example"));
        let server_b = server_cache_key(&test_identity("b", "https://b.example"));

        let mut store = SettingsCacheStore::default();
        let mut entry_a = CachedSettingsEntry {
            updated_at_ms: 100,
            config: Some(json!({ "model": "gpt-5" })),
            server_host: Some(ServerHost {
                name: "vps-a".into(),
                os: "linux".into(),
                arch: "x86_64".into(),
                version: "0.1.9".into(),
                platform: Some("Railway".into()),
            }),
            profiles: Some(vec![ProviderProfileSummary {
                id: "p1".into(),
                name: "OpenAI".into(),
                provider_kind: "openai".into(),
                auth_method: Some("oauth".into()),
                base_url: None,
                default_model: "gpt-5".into(),
            }]),
            task_retention: Some(TaskRetentionPolicy {
                archive_days: 7,
                trim_days: 30,
                delete_days: 90,
            }),
            ..Default::default()
        };
        entry_a.set_credentials(&json!({
            "gemini_api_key": "sk-secret",
            "tinyfish_api_key": ""
        }));
        entry_a
            .usage_overviews
            .insert("7d".into(), json!({ "since": "2026-12-18" }));

        let entry_b = CachedSettingsEntry {
            updated_at_ms: 200,
            config: Some(json!({ "model": "claude-sonnet" })),
            ..Default::default()
        };

        store.servers.insert(server_a.clone(), entry_a.clone());
        store.servers.insert(server_b.clone(), entry_b.clone());

        save_to(&path, &store).expect("save_to");
        let loaded = load_from(&path);

        assert_eq!(loaded.version, CURRENT_VERSION);
        assert_eq!(loaded.servers.get(&server_a), Some(&entry_a));
        assert_eq!(loaded.servers.get(&server_b), Some(&entry_b));
        assert_ne!(
            loaded
                .servers
                .get(&server_a)
                .and_then(|e| e.config.as_ref()),
            loaded
                .servers
                .get(&server_b)
                .and_then(|e| e.config.as_ref())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn credentials_are_scrubbed_on_set_and_on_save() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings-cache.json");

        let raw_creds = json!({
            "gemini_api_key": "AIza-super-secret",
            "tinyfish_api_key": "   ",
            "typesafe_api_key": "",
            "profiles": {
                "prof-1": {
                    "api_key": "sk-or-v1-raw-key",
                    "empty_key": ""
                }
            }
        });

        let scrubbed = scrub_credentials_value(&raw_creds);
        assert_eq!(
            scrubbed,
            json!({
                "gemini_api_key": "***",
                "tinyfish_api_key": "",
                "typesafe_api_key": "",
                "profiles": {
                    "prof-1": {
                        "api_key": "***",
                        "empty_key": ""
                    }
                }
            })
        );

        // Even if raw credentials are placed directly on the struct, save_to scrubs them.
        let mut store = SettingsCacheStore::default();
        store.servers.insert(
            "srv".into(),
            CachedSettingsEntry {
                credentials: Some(raw_creds),
                ..Default::default()
            },
        );
        save_to(&path, &store).expect("save_to");

        let text = fs::read_to_string(&path).expect("read");
        assert!(!text.contains("AIza-super-secret"));
        assert!(!text.contains("sk-or-v1-raw-key"));
        assert!(text.contains("***"));
    }

    #[test]
    fn corrupt_or_wrong_version_file_returns_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing.json");
        assert_eq!(load_from(&missing), SettingsCacheStore::default());

        let corrupt = dir.path().join("corrupt.json");
        fs::write(&corrupt, "{ not valid json").expect("write");
        assert_eq!(load_from(&corrupt), SettingsCacheStore::default());

        let old_version = dir.path().join("old.json");
        fs::write(&old_version, r#"{"version":999,"servers":{"a":{}}}"#).expect("write");
        assert_eq!(load_from(&old_version), SettingsCacheStore::default());
    }

    #[test]
    fn pruning_keeps_newest_servers_within_limit() {
        let mut store = SettingsCacheStore::default();
        for i in 0..(MAX_CACHED_SERVERS + 3) {
            store.servers.insert(
                format!("server-{i}"),
                CachedSettingsEntry {
                    updated_at_ms: i as i64,
                    ..Default::default()
                },
            );
        }
        prune_oldest_entries(&mut store);
        assert_eq!(store.servers.len(), MAX_CACHED_SERVERS);
        assert!(!store.servers.contains_key("server-0"));
        assert!(!store.servers.contains_key("server-1"));
        assert!(!store.servers.contains_key("server-2"));
        for i in 3..(MAX_CACHED_SERVERS + 3) {
            assert!(store.servers.contains_key(&format!("server-{i}")));
        }
        let _ = ServerKind::Local;
    }
}
