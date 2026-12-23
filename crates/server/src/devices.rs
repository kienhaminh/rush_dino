//! Desktops registered with their own Ed25519 key (`operator_devices`) and the one-time connect
//! codes that register them (`operator_connect_codes`). The live keys sit in memory so request
//! auth never waits on SQLite; every change goes to the database first.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
};

use ed25519_dalek::VerifyingKey;
use rushdino_common::{time::unix_secs, AppError, RefusalKind, Result};
use rushdino_security::device_auth::{
    clean_device_name, connect_token_hash, decode_public_key, encode_public_key, is_connect_token,
    new_connect_token, new_device_id, CONNECT_CODE_TTL_SECS,
};
use serde::Serialize;
use sqlx::SqlitePool;

/// How often a device's `last_seen_at` is written at most.
const LAST_SEEN_EVERY_SECS: u64 = 60;
/// The environment variable a container's template fills with a random setup token.
pub const SETUP_CODE_ENV: &str = "RUSHDINO_SETUP_CODE";
/// The API generation this server speaks (`/healthz`). 2: desktops sign with their own device
/// key and pairing registers that key instead of handing out the operator secret. 3: signatures
/// cover the query string, and servers have a remote port that pins its certificate.
pub const API_VERSION: u32 = 3;
/// The oldest desktop API generation this server still serves: older desktops sign without the
/// query string.
pub const MIN_CLIENT_API_VERSION: u32 = 3;
/// What this server offers desktops: the highest level in `crates/desktop/api-contract.txt`,
/// whose routes and fields a server at this level serves. A desktop refuses to show a server's
/// data below its own level. The repo rules keep it equal to the desktop's `DESKTOP_API_LEVEL`.
pub const API_LEVEL: u32 = 10;

/// The name desktops show for this server.
pub fn server_display_name() -> String {
    ["RUSHDINO_SERVER_NAME", "TS_HOSTNAME", "HOSTNAME"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .map(|val| val.trim().to_owned())
                .filter(|val| !val.is_empty())
        })
        .unwrap_or_else(|| "RushDino Server".to_owned())
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub public_key: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

/// Where a connect code was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeSource {
    Cli,
    Desktop,
}

impl CodeSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Desktop => "desktop",
        }
    }
}

pub struct DeviceRegistry {
    pool: Arc<SqlitePool>,
    live: RwLock<HashMap<String, VerifyingKey>>,
    last_written: Mutex<HashMap<String, u64>>,
}

impl DeviceRegistry {
    pub async fn load(pool: Arc<SqlitePool>) -> Result<Self> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT id, public_key FROM operator_devices WHERE revoked_at IS NULL")
                .fetch_all(pool.as_ref())
                .await?;
        let live = rows
            .into_iter()
            .filter_map(|(id, key)| decode_public_key(&key).map(|key| (id, key)))
            .collect();
        Ok(Self {
            pool,
            live: RwLock::new(live),
            last_written: Mutex::default(),
        })
    }

    /// The key of a device that is registered and not revoked.
    pub fn key_of(&self, device_id: &str) -> Option<VerifyingKey> {
        self.live
            .read()
            .expect("device keys lock")
            .get(device_id)
            .copied()
    }

    /// Records that a device signed a request, at most once a minute per device.
    pub fn touch(self: &Arc<Self>, device_id: &str) {
        let now = unix_secs();
        {
            let mut written = self.last_written.lock().expect("last seen lock");
            if written
                .get(device_id)
                .is_some_and(|at| now.saturating_sub(*at) < LAST_SEEN_EVERY_SECS)
            {
                return;
            }
            written.insert(device_id.to_owned(), now);
        }
        let registry = Arc::clone(self);
        let device_id = device_id.to_owned();
        tokio::spawn(async move {
            if let Err(error) =
                sqlx::query("UPDATE operator_devices SET last_seen_at = ? WHERE id = ?")
                    .bind(now as i64)
                    .bind(&device_id)
                    .execute(registry.pool.as_ref())
                    .await
            {
                tracing::warn!(%device_id, %error, "could not record when a device was last seen");
            }
        });
    }

    /// Registers `public_key` for a caller that already proved it is the operator (a signed
    /// request, or a pairing the operator approved). Registering a live key again returns it.
    pub async fn register(&self, name: &str, public_key: &VerifyingKey) -> Result<Device> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let device = insert_device(&mut tx, name, public_key).await?;
        tx.commit().await?;
        self.remember(&device);
        Ok(device)
    }

    /// Trades a one-time connect token for registering `public_key`. Every failure reads the same
    /// to the caller, so a guess learns nothing about which codes exist.
    pub async fn redeem(
        &self,
        token: &str,
        name: &str,
        public_key: &VerifyingKey,
    ) -> Result<Device> {
        let refused = || AppError::Refused {
            kind: RefusalKind::Forbidden,
            code: "connect_code_invalid",
            message: "This connect code can't be used.".to_owned(),
        };
        if !is_connect_token(token) {
            return Err(refused());
        }
        let now = unix_secs() as i64;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let claimed = sqlx::query(
            "UPDATE operator_connect_codes SET used_at = ?
             WHERE token_hash = ? AND used_at IS NULL AND (expires_at IS NULL OR expires_at > ?)",
        )
        .bind(now)
        .bind(connect_token_hash(token))
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if claimed.rows_affected() != 1 {
            // A response may be lost after the transaction commits. Only the same key can
            // recover that registration; a used code never authorizes another device.
            let existing = sqlx::query_as::<_, DeviceRow>(
                "SELECT d.id, d.name, d.public_key, d.created_at, d.last_seen_at, d.revoked_at
                 FROM operator_connect_codes c JOIN operator_devices d ON d.id = c.device_id
                 WHERE c.token_hash = ? AND c.used_at IS NOT NULL
                   AND (c.expires_at IS NULL OR c.expires_at > ?)
                   AND d.public_key = ? AND d.revoked_at IS NULL",
            )
            .bind(connect_token_hash(token))
            .bind(now)
            .bind(encode_public_key(public_key))
            .fetch_optional(&mut *tx)
            .await?;
            return existing.map(Device::from).ok_or_else(refused);
        }
        let device = insert_device(&mut tx, name, public_key).await?;
        sqlx::query("UPDATE operator_connect_codes SET device_id = ? WHERE token_hash = ?")
            .bind(&device.id)
            .bind(connect_token_hash(token))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.remember(&device);
        Ok(device)
    }

    /// A new connect token that lives for 15 minutes. Unused codes made earlier from the CLI or a
    /// desktop stop working; a container's setup code is left alone.
    pub async fn create_code(&self, source: CodeSource) -> Result<(String, u64)> {
        let token = new_connect_token();
        let now = unix_secs() as i64;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM operator_connect_codes
             WHERE used_at IS NULL AND source IN ('cli', 'desktop')",
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO operator_connect_codes (token_hash, source, created_at, expires_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(connect_token_hash(&token))
        .bind(source.as_str())
        .bind(now)
        .bind(now + CONNECT_CODE_TTL_SECS as i64)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((token, CONNECT_CODE_TTL_SECS))
    }

    /// Railway operators generate expiring CLI codes. Other containers may use a setup code.
    pub(crate) async fn configure_setup_code(
        &self,
        railway: bool,
        token: Option<&str>,
    ) -> Result<()> {
        if railway {
            sqlx::query("DELETE FROM operator_connect_codes WHERE source = 'setup' AND expires_at IS NULL AND used_at IS NULL")
                .execute(self.pool.as_ref()).await?;
        } else if let Some(token) = token.filter(|token| !token.trim().is_empty()) {
            self.accept_setup_code(token).await?;
        }
        Ok(())
    }

    /// Accepts `token` (from `RUSHDINO_SETUP_CODE`) as a connect code until it is used once, also
    /// across restarts: a used setup code stays used even while the variable keeps it.
    pub async fn accept_setup_code(&self, token: &str) -> Result<()> {
        let token = token.trim();
        if !is_connect_token(token) {
            tracing::warn!(
                "{SETUP_CODE_ENV} is set but is not 20-128 letters, digits, '-' or '_'; ignored"
            );
            return Ok(());
        }
        sqlx::query(
            "INSERT OR IGNORE INTO operator_connect_codes (token_hash, source, created_at)
             VALUES (?, 'setup', ?)",
        )
        .bind(connect_token_hash(token))
        .bind(unix_secs() as i64)
        .execute(self.pool.as_ref())
        .await?;
        Ok(())
    }

    pub async fn list(&self) -> Result<Vec<Device>> {
        let rows = sqlx::query_as::<_, DeviceRow>(
            "SELECT id, name, public_key, created_at, last_seen_at, revoked_at
             FROM operator_devices ORDER BY created_at, id",
        )
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows.into_iter().map(Device::from).collect())
    }

    pub async fn rename(&self, device_id: &str, name: &str) -> Result<Device> {
        let name = valid_name(name)?;
        let updated = sqlx::query("UPDATE operator_devices SET name = ? WHERE id = ?")
            .bind(&name)
            .bind(device_id)
            .execute(self.pool.as_ref())
            .await?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("device {device_id}")));
        }
        self.get(device_id).await
    }

    /// Stops the device's key from signing anything; the row stays so the list shows it.
    pub async fn revoke(&self, device_id: &str) -> Result<Device> {
        sqlx::query(
            "UPDATE operator_devices SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(unix_secs() as i64)
        .bind(device_id)
        .execute(self.pool.as_ref())
        .await?;
        self.live
            .write()
            .expect("device keys lock")
            .remove(device_id);
        self.get(device_id).await
    }

    async fn get(&self, device_id: &str) -> Result<Device> {
        sqlx::query_as::<_, DeviceRow>(
            "SELECT id, name, public_key, created_at, last_seen_at, revoked_at
             FROM operator_devices WHERE id = ?",
        )
        .bind(device_id)
        .fetch_optional(self.pool.as_ref())
        .await?
        .map(Device::from)
        .ok_or_else(|| AppError::NotFound(format!("device {device_id}")))
    }

    fn remember(&self, device: &Device) {
        if device.revoked_at.is_some() {
            return;
        }
        if let Some(key) = decode_public_key(&device.public_key) {
            self.live
                .write()
                .expect("device keys lock")
                .insert(device.id.clone(), key);
        }
    }
}

#[derive(sqlx::FromRow)]
struct DeviceRow {
    id: String,
    name: String,
    public_key: String,
    created_at: i64,
    last_seen_at: Option<i64>,
    revoked_at: Option<i64>,
}

impl From<DeviceRow> for Device {
    fn from(row: DeviceRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            public_key: row.public_key,
            created_at: row.created_at,
            last_seen_at: row.last_seen_at,
            revoked_at: row.revoked_at,
        }
    }
}

fn valid_name(name: &str) -> Result<String> {
    clean_device_name(name).ok_or_else(|| AppError::Refused {
        kind: RefusalKind::Invalid,
        code: "invalid_device_name",
        message: "A device name is 1 to 64 printable characters.".to_owned(),
    })
}

async fn insert_device(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    name: &str,
    public_key: &VerifyingKey,
) -> Result<Device> {
    let name = valid_name(name)?;
    let encoded = encode_public_key(public_key);
    if let Some(existing) = sqlx::query_as::<_, DeviceRow>(
        "SELECT id, name, public_key, created_at, last_seen_at, revoked_at
         FROM operator_devices WHERE public_key = ?",
    )
    .bind(&encoded)
    .fetch_optional(&mut **tx)
    .await?
    {
        if existing.revoked_at.is_some() {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "device_revoked",
                message: "This device key was revoked. Remove the server in the desktop app and \
                          connect again to make a new key."
                    .to_owned(),
            });
        }
        return Ok(existing.into());
    }
    let device = Device {
        id: new_device_id(),
        name,
        public_key: encoded,
        created_at: unix_secs() as i64,
        last_seen_at: None,
        revoked_at: None,
    };
    sqlx::query(
        "INSERT INTO operator_devices (id, name, public_key, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind(&device.id)
    .bind(&device.name)
    .bind(&device.public_key)
    .bind(device.created_at)
    .execute(&mut **tx)
    .await?;
    Ok(device)
}

/// Records who joined or left in the security log.
pub(crate) async fn record_device(pool: &SqlitePool, kind: &str, device: &Device, via: &str) {
    rushdino_common::security_log::record_or_warn(
        pool,
        rushdino_common::security_log::NewEvent::system(
            kind,
            &device.id,
            serde_json::json!({ "name": device.name, "via": via }),
        ),
    )
    .await;
}

#[cfg(test)]
#[path = "devices_tests.rs"]
mod tests;
