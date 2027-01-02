use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::client::keychain::SECRET_STORE_LABEL;
use crate::client::{Credential, SecretStore, ServerKind};
use crate::models::{AgentSummary, ChatMessage, HealthResponse, TeamMessage};

/// Desktop currently prioritizes the local server on this computer while remote
/// server pairing and management are marked Coming soon in the UI.
pub(crate) const REMOTE_SERVERS_ENABLED: bool = false;

/// How often chat roster and active direct-message data refresh while the server is ready.
pub(super) const INSPECTOR_REFRESH: Duration = Duration::from_secs(10);
/// How often to refresh visible surfaces and server health.
pub(super) const PERIODIC_REFRESH: Duration = Duration::from_secs(5);
/// How long the provider model catalog stays fresh before re-fetching on navigation.
pub(super) const SETUP_CATALOG_TTL: Duration = Duration::from_secs(300);
/// Minimum interval between mid-turn metadata refreshes triggered by SSE snapshots.
pub(super) const FEED_METADATA_COOLDOWN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSectionKind {
    /// The models the bots think with and the services they call with a key.
    #[default]
    #[serde(alias = "models")]
    Providers,
    /// Ready-made connectors (Gmail, GitHub…) the bots can use, and signing in to them.
    Connectors,
    /// Connectors → MCP servers. Keep the saved section key so restoring opens the right tab.
    McpServers,
    /// What the bots used: cost, tokens, runs (once "Metrics").
    #[serde(alias = "metrics")]
    Usage,
    /// The server this desktop talks to.
    #[serde(alias = "general", alias = "security", alias = "devices")]
    Server,
    /// This desktop app: appearance, its version, Developer mode.
    App,
    /// Runs and grants within the sandbox.
    Sandbox,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavSection {
    #[default]
    #[serde(alias = "team")]
    Chat,
    Brain,
    Spaces,
    Plugins,
    #[serde(alias = "board")]
    Tasks,
    Settings,
}

impl NavSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Brain => "Brain",
            Self::Spaces => "Space",
            Self::Plugins => "Plugins",
            Self::Tasks => "Tasks",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    Unconfigured,
    Starting,
    Ready(HealthResponse),
    Error(String),
    Stopped,
}

impl ServerStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveServerInfo {
    pub profile_id: Option<String>,
    pub name: String,
    pub kind: ServerKind,
    pub api_url: Option<String>,
    pub from_env: bool,
}

/// Non-secret identity of the selected server, stable across client reconnects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServerIdentity {
    profile_id: Option<String>,
    kind: ServerKind,
    endpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionChange {
    None,
    ReconnectedSameServer,
    SwitchedServer,
}

pub(crate) fn classify_connection_change(
    prev_gen: u64,
    next_gen: u64,
    prev_identity: Option<&ServerIdentity>,
    next_identity: Option<&ServerIdentity>,
) -> ConnectionChange {
    if prev_identity != next_identity {
        ConnectionChange::SwitchedServer
    } else if next_gen != prev_gen {
        ConnectionChange::ReconnectedSameServer
    } else {
        ConnectionChange::None
    }
}

impl ServerIdentity {
    pub(super) fn chat_draft_scope(&self, conversation: &str, peer: Option<&str>) -> String {
        let (kind, id) = peer.map_or(("conversation", conversation), |id| ("peer", id));
        serde_json::to_string(&(self, kind, id)).expect("chat identity serializes")
    }

    pub(crate) fn draft_scope_for_target(
        &self,
        target: &crate::client::cache::sources::DraftTarget,
    ) -> String {
        use crate::client::cache::sources::DraftTarget;
        match target {
            DraftTarget::Chat {
                conversation, peer, ..
            } => self.chat_draft_scope(conversation, peer.as_deref()),
        }
    }
}

impl ActiveServerInfo {
    pub(super) fn identity(&self) -> ServerIdentity {
        ServerIdentity {
            profile_id: self.profile_id.clone(),
            kind: self.kind,
            endpoint: if self.kind == ServerKind::Local && !self.from_env {
                None
            } else {
                self.api_url.clone()
            },
        }
    }
}

/// Pairing and automatic retries already have the credential for this profile.
pub(super) fn profile_credential(
    profile_id: &str,
    known: Option<(String, Credential)>,
    store: &dyn SecretStore,
) -> Result<Credential, String> {
    if let Some((id, credential)) = known
        && id == profile_id
    {
        return Ok(credential);
    }
    let stored = store.load_secret(profile_id)
        .map_err(|err| format!("Could not read credential from {SECRET_STORE_LABEL}: {err}"))?
        .ok_or_else(|| format!("No saved key for this server in {SECRET_STORE_LABEL}. Open Switch server and paste a new connect code to pair this device again."))?;
    Credential::from_stored(&stored)
}

#[derive(Debug, Clone)]
pub(super) struct OptimisticMessage {
    pub(super) conversation_id: String,
    pub(super) base_len: usize,
    pub(super) message: ChatMessage,
}

pub(super) struct OptimisticDirectMessage {
    pub(super) bot_id: String,
    pub(super) base_len: usize,
    pub(super) message: TeamMessage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotMetadataRefresh {
    None,
    Immediate,
    Debounced,
}

pub fn classify_snapshot_metadata_refresh(
    prev_run_active: bool,
    next_run_active: bool,
    messages_changed: bool,
    run_changed: bool,
) -> SnapshotMetadataRefresh {
    if prev_run_active && !next_run_active {
        SnapshotMetadataRefresh::Immediate
    } else if messages_changed || run_changed {
        SnapshotMetadataRefresh::Debounced
    } else {
        SnapshotMetadataRefresh::None
    }
}

pub fn sort_agents_list(agents: &mut [AgentSummary]) {
    agents.sort_by(|a, b| {
        (!a.is_main())
            .cmp(&(!b.is_main()))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod source_identity_tests {
    use super::*;

    #[test]
    fn retry_reuses_only_the_selected_profiles_credential() {
        use crate::client::keychain::FileSecretStore;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.json");
        let store = FileSecretStore::new(path.clone(), None);
        store.save_secret("b", "bb").unwrap();
        let a = Credential::operator_hex("aa").unwrap();
        let for_a = || Some(("a".to_owned(), a.clone()));
        assert_eq!(
            profile_credential("b", for_a(), &store)
                .unwrap()
                .to_stored(),
            "bb"
        );
        std::fs::write(path, "unreadable as JSON").unwrap();
        for _ in 0..3 {
            assert_eq!(profile_credential("a", for_a(), &store).unwrap(), a);
        }
        assert!(profile_credential("a", None, &store).is_err());
    }

    #[test]
    fn saved_server_identity_survives_reconnect_but_rejects_another_server() {
        let mut server = ActiveServerInfo {
            profile_id: Some("server-a".into()),
            name: "Server".into(),
            kind: ServerKind::Remote,
            api_url: Some("https://one.example".into()),
            from_env: false,
        };
        let original = server.identity();
        server.name = "Renamed".into();
        assert_eq!(original, server.identity());
        server.profile_id = Some("server-b".into());
        assert_ne!(original, server.identity());
        server.profile_id = Some("server-a".into());
        server.api_url = Some("https://two.example".into());
        assert_ne!(original, server.identity());
        server.kind = ServerKind::Local;
        server.api_url = None;
        let local = server.identity();
        server.api_url = Some("http://127.0.0.1:1234".into());
        assert_eq!(local, server.identity());
    }
}
