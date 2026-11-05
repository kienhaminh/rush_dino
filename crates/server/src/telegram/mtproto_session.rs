use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use grammers_session::{
    storages::MemorySession,
    types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState},
    BoxFuture, Session, SessionData,
};
use rushdino_common::{config::lock_config, CredentialsConfig};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct SavedSession {
    fingerprint: String,
    home_dc: i32,
    dc_options: Vec<DcOption>,
}

pub(super) struct DurableSession {
    memory: MemorySession,
    saved: Mutex<SavedSession>,
    config_path: PathBuf,
    credentials_path: PathBuf,
}

fn safe_io(_: impl std::fmt::Display) -> io::Error {
    io::Error::other("Telegram session could not be persisted.")
}

impl DurableSession {
    pub(super) fn load(
        config_path: &Path,
        credentials_path: &Path,
        credentials: &CredentialsConfig,
    ) -> io::Result<Self> {
        let fingerprint = super::mtproto::credential_fingerprint(credentials);
        let saved = credentials
            .telegram_mtproto_session
            .as_deref()
            .map(serde_json::from_str::<SavedSession>)
            .transpose()
            .map_err(safe_io)?
            .filter(|saved| saved.fingerprint == fingerprint);
        let mut data = SessionData::default();
        if let Some(saved) = &saved {
            data.home_dc = saved.home_dc;
            for option in &saved.dc_options {
                data.dc_options.insert(option.id, option.clone());
            }
        }
        let saved = saved.unwrap_or_else(|| SavedSession {
            fingerprint,
            home_dc: data.home_dc,
            dc_options: data.dc_options.values().cloned().collect(),
        });
        Ok(Self {
            memory: data.into(),
            saved: Mutex::new(saved),
            config_path: config_path.into(),
            credentials_path: credentials_path.into(),
        })
    }

    fn persist(&self, change: impl FnOnce(&mut SavedSession)) -> io::Result<()> {
        let mut saved = self.saved.lock().map_err(safe_io)?;
        let _guard = lock_config(&self.config_path).map_err(safe_io)?;
        let mut credentials =
            CredentialsConfig::load_from_path(&self.credentials_path).map_err(safe_io)?;
        if super::mtproto::credential_fingerprint(&credentials.with_env_fallbacks())
            != saved.fingerprint
        {
            return Err(io::Error::other(
                "Telegram credentials changed; reconnect required.",
            ));
        }
        // Reload after comparing environment fallbacks so secrets from the environment are not copied to disk.
        credentials = CredentialsConfig::load_from_path(&self.credentials_path).map_err(safe_io)?;
        change(&mut saved);
        credentials.telegram_mtproto_session =
            Some(serde_json::to_string(&*saved).map_err(safe_io)?);
        credentials
            .save_to_path(&self.credentials_path)
            .map_err(safe_io)
    }
}

impl Session for DurableSession {
    type Error = io::Error;
    fn home_dc_id(&self) -> io::Result<i32> {
        self.memory.home_dc_id().map_err(safe_io)
    }
    fn dc_option(&self, id: i32) -> io::Result<Option<DcOption>> {
        self.memory.dc_option(id).map_err(safe_io)
    }
    fn set_home_dc_id(&self, id: i32) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move {
            self.persist(|s| s.home_dc = id)?;
            self.memory.set_home_dc_id(id).await.map_err(safe_io)
        })
    }
    fn set_dc_option(&self, option: &DcOption) -> BoxFuture<'_, io::Result<()>> {
        let option = option.clone();
        Box::pin(async move {
            self.persist(|s| {
                s.dc_options.retain(|o| o.id != option.id);
                s.dc_options.push(option.clone());
            })?;
            self.memory.set_dc_option(&option).await.map_err(safe_io)
        })
    }
    fn peer(&self, id: PeerId) -> BoxFuture<'_, io::Result<Option<PeerInfo>>> {
        Box::pin(async move { self.memory.peer(id).await.map_err(safe_io) })
    }
    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move { self.memory.cache_peer(peer).await.map_err(safe_io) })
    }
    fn updates_state(&self) -> BoxFuture<'_, io::Result<UpdatesState>> {
        Box::pin(async move { self.memory.updates_state().await.map_err(safe_io) })
    }
    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, io::Result<()>> {
        Box::pin(async move { self.memory.set_update_state(update).await.map_err(safe_io) })
    }
}
