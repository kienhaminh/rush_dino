//! Per-server client-side cache for the desktop app (stale-while-revalidate).
//!
//! Data is split into five domain buckets under `<config>/rushdino-desktop/client-cache/<server>/`
//! so frequent chat writes never rewrite large Space trees or Brain records:
//! - `workspace.json`: bots, conversations list, tasks, attention, telegram, activity, models, notes
//! - `chats.json`: recent messages for Home conversations and peer direct chats
//! - `spaces.json`: Space list, folder trees, presence, and opened file details
//! - `brain.json`: derived memory records, near collisions, pins, changelog, and skills
//! - `social.json`: groups list/details, channels list/picked/details, and bot routines/skills
//!
//! In-memory reads stay zero-copy-fast and disk writes are coalesced per bucket on Tokio's
//! blocking pool so the UI thread never waits on disk I/O.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::models::brain::{
    BrainChange, DerivedRecord, NearCollision, PinnedInstruction, SkillRecord,
};
use crate::models::spaces::{FileDetail, FolderSpace, SpacePresence, SpaceTree};
use crate::models::{
    AgentSummary, AttentionItem, AvailableModel, BotTask, BotTaskNote, BotTelegramStatus,
    ChatMessage, ConversationSummary, ProviderProfileSummary, PurgedStats,
    SystemCapabilitiesResponse, TeamMessage,
};
use crate::state::ServerIdentity;

pub const APP_CACHE_DIR_ENV: &str = "RUSHDINO_DESKTOP_APP_CACHE_DIR";

const CURRENT_VERSION: u32 = 1;
const MAX_CACHED_SERVERS: usize = 8;
const MAX_CACHED_CONVERSATIONS: usize = 12;
const MAX_CACHED_CONVERSATION_MESSAGES: usize = 80;
const MAX_CACHED_DIRECT_BOTS: usize = 12;
const MAX_CACHED_DIRECT_MESSAGES: usize = 50;
pub(crate) const MAX_CACHED_TEAM_ACTIVITY: usize = 100;
const MAX_CACHED_BOARD_TASK_NOTES: usize = 20;
const MAX_CACHED_FILE_DETAILS: usize = 60;
const MAX_CACHED_GROUP_DETAILS: usize = 20;
const MAX_CACHED_CHANNEL_DETAILS: usize = 15;
const MAX_CACHED_ROUTINES: usize = 16;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

static WORKSPACE_BUCKET: OnceLock<BucketCache<WorkspaceCache>> = OnceLock::new();
static CHATS_BUCKET: OnceLock<BucketCache<ChatsCache>> = OnceLock::new();
static SPACES_BUCKET: OnceLock<BucketCache<SpacesCache>> = OnceLock::new();
static BRAIN_BUCKET: OnceLock<BucketCache<BrainCache>> = OnceLock::new();
static SOCIAL_BUCKET: OnceLock<BucketCache<SocialCache>> = OnceLock::new();

fn workspace_bucket() -> &'static BucketCache<WorkspaceCache> {
    WORKSPACE_BUCKET.get_or_init(BucketCache::default)
}

fn chats_bucket() -> &'static BucketCache<ChatsCache> {
    CHATS_BUCKET.get_or_init(BucketCache::default)
}

fn spaces_bucket() -> &'static BucketCache<SpacesCache> {
    SPACES_BUCKET.get_or_init(BucketCache::default)
}

fn brain_bucket() -> &'static BucketCache<BrainCache> {
    BRAIN_BUCKET.get_or_init(BucketCache::default)
}

fn social_bucket() -> &'static BucketCache<SocialCache> {
    SOCIAL_BUCKET.get_or_init(BucketCache::default)
}

pub fn cache_root_dir() -> PathBuf {
    if let Ok(path) = std::env::var(APP_CACHE_DIR_ENV)
        && !path.trim().is_empty()
    {
        return PathBuf::from(path);
    }
    #[cfg(test)]
    {
        use std::sync::LazyLock;
        static TEST_BASE: LazyLock<tempfile::TempDir> =
            LazyLock::new(|| tempfile::tempdir().expect("app cache test tempdir"));
        TEST_BASE.path().join("client-cache")
    }
    #[cfg(not(test))]
    {
        super::profiles::servers_file_path().with_file_name("client-cache")
    }
}

pub(crate) fn server_dir_name(identity: &ServerIdentity) -> String {
    let encoded = serde_json::to_string(identity).expect("ServerIdentity serializes");
    hex::encode(Sha256::digest(encoded.as_bytes()))
}

fn bucket_path(identity: &ServerIdentity, file: &str) -> PathBuf {
    cache_root_dir().join(server_dir_name(identity)).join(file)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn truncate_tail<T>(mut items: Vec<T>, max_len: usize) -> Vec<T> {
    if items.len() > max_len {
        let drop_count = items.len() - max_len;
        items.drain(0..drop_count);
    }
    items
}

fn prune_map_by_ts<V>(map: &mut HashMap<String, V>, max_len: usize, ts: impl Fn(&V) -> i64) {
    if map.len() <= max_len {
        return;
    }
    let mut keys: Vec<(String, i64)> = map.iter().map(|(k, v)| (k.clone(), ts(v))).collect();
    keys.sort_by_key(|(_, updated)| *updated);
    let remove_count = map.len().saturating_sub(max_len);
    for (key, _) in keys.into_iter().take(remove_count) {
        map.remove(&key);
    }
}

fn prune_old_server_dirs(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<(PathBuf, std::time::SystemTime)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if !meta.is_dir() {
                return None;
            }
            let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            Some((entry.path(), modified))
        })
        .collect();
    if dirs.len() <= MAX_CACHED_SERVERS {
        return;
    }
    dirs.sort_by_key(|(_, modified)| *modified);
    let remove_count = dirs.len().saturating_sub(MAX_CACHED_SERVERS);
    for (dir, _) in dirs.into_iter().take(remove_count) {
        let _ = fs::remove_dir_all(dir);
    }
}

fn create_private_dir_all(path: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
}

pub(crate) trait VersionedCache:
    Default + Serialize + DeserializeOwned + Clone + Send + 'static
{
    fn version(&self) -> u32;
    fn set_version(&mut self, version: u32);
    fn touch(&mut self, updated_at_ms: i64);
}

pub(crate) fn load_json_from<T: VersionedCache>(path: &Path) -> T {
    let Ok(raw) = fs::read_to_string(path) else {
        return T::default();
    };
    let Ok(value) = serde_json::from_str::<T>(&raw) else {
        return T::default();
    };
    if value.version() != CURRENT_VERSION {
        return T::default();
    }
    value
}

pub(crate) fn save_json_to<T: VersionedCache>(path: &Path, value: &T) -> anyhow::Result<()> {
    let is_new_server_dir = path.parent().is_some_and(|parent| !parent.exists());
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        create_private_dir_all(parent)?;
    }
    if is_new_server_dir && let Some(root) = path.parent().and_then(Path::parent) {
        prune_old_server_dirs(root);
    }

    let mut stamped = value.clone();
    stamped.set_version(CURRENT_VERSION);
    let json = serde_json::to_string(&stamped)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("app-cache");
    let tmp = path.with_file_name(format!("{stem}.tmp.{}.{seq}", std::process::id()));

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

struct BucketCache<T> {
    entries: Mutex<HashMap<PathBuf, (T, u64)>>,
    write_lock: Mutex<()>,
}

impl<T> Default for BucketCache<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            write_lock: Mutex::new(()),
        }
    }
}

impl<T: VersionedCache> BucketCache<T> {
    fn load(&self, path: &Path) -> T {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached, _)) = guard.get(path) {
            return cached.clone();
        }
        let loaded = load_json_from::<T>(path);
        guard.insert(path.to_path_buf(), (loaded.clone(), 0));
        loaded
    }

    fn update(
        &'static self,
        path: PathBuf,
        rt: &tokio::runtime::Handle,
        mutate: impl FnOnce(&mut T),
    ) {
        let (snapshot, seq) = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard
                .entry(path.clone())
                .or_insert_with(|| (load_json_from::<T>(&path), 0));
            mutate(&mut entry.0);
            entry.0.set_version(CURRENT_VERSION);
            entry.0.touch(now_ms());
            entry.1 = entry.1.wrapping_add(1);
            (entry.0.clone(), entry.1)
        };

        rt.spawn_blocking(move || {
            let _write_guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
            // Coalesce bursts: skip disk write when a newer mutation already superseded this snapshot.
            let latest_seq = {
                let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
                guard.get(&path).map(|(_, s)| *s)
            };
            if latest_seq.is_some_and(|latest| latest != seq) {
                return;
            }
            if let Err(err) = save_json_to(&path, &snapshot) {
                log::warn!("Failed to persist app cache {}: {err:#}", path.display());
            }
        });
    }
}

// --- Bucket 1: Workspace ---

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedTaskNotes {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub items: Vec<BotTaskNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceCache {
    pub version: u32,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents: Option<Vec<AgentSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversations: Option<Vec<ConversationSummary>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_tasks: Option<Vec<BotTask>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purged_tasks: Option<PurgedStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_items: Option<Vec<AttentionItem>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub telegram_status: HashMap<String, BotTelegramStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_activity: Option<Vec<TeamMessage>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub peer_direct_previews: HashMap<String, TeamMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_profiles: Option<Vec<ProviderProfileSummary>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub provider_models: HashMap<String, Vec<AvailableModel>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<SystemCapabilitiesResponse>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub board_task_notes: HashMap<String, CachedTaskNotes>,
}

impl Default for WorkspaceCache {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            updated_at_ms: 0,
            agents: None,
            conversations: None,
            bot_tasks: None,
            purged_tasks: None,
            attention_items: None,
            telegram_status: HashMap::new(),
            team_activity: None,
            peer_direct_previews: HashMap::new(),
            provider_profiles: None,
            provider_models: HashMap::new(),
            capabilities: None,
            board_task_notes: HashMap::new(),
        }
    }
}

impl WorkspaceCache {
    pub fn put_board_task_notes(&mut self, task_id: String, items: Vec<BotTaskNote>) {
        self.board_task_notes.insert(
            task_id,
            CachedTaskNotes {
                updated_at_ms: now_ms(),
                items,
            },
        );
        prune_map_by_ts(
            &mut self.board_task_notes,
            MAX_CACHED_BOARD_TASK_NOTES,
            |v| v.updated_at_ms,
        );
    }
}

impl VersionedCache for WorkspaceCache {
    fn version(&self) -> u32 {
        self.version
    }
    fn set_version(&mut self, version: u32) {
        self.version = version;
    }
    fn touch(&mut self, updated_at_ms: i64) {
        self.updated_at_ms = updated_at_ms;
    }
}

// --- Bucket 2: Chats ---

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedConversation {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub has_older: bool,
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedDirectBot {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default)]
    pub messages: Vec<TeamMessage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatsCache {
    pub version: u32,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub conversations: HashMap<String, CachedConversation>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub direct_bots: HashMap<String, CachedDirectBot>,
}

impl Default for ChatsCache {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            updated_at_ms: 0,
            conversations: HashMap::new(),
            direct_bots: HashMap::new(),
        }
    }
}

impl ChatsCache {
    pub fn put_conversation(&mut self, id: String, messages: Vec<ChatMessage>, has_older: bool) {
        let messages = truncate_tail(messages, MAX_CACHED_CONVERSATION_MESSAGES);
        self.conversations.insert(
            id,
            CachedConversation {
                updated_at_ms: now_ms(),
                has_older,
                messages,
            },
        );
        prune_map_by_ts(&mut self.conversations, MAX_CACHED_CONVERSATIONS, |v| {
            v.updated_at_ms
        });
    }

    pub fn put_direct_bot(&mut self, bot_id: String, messages: Vec<TeamMessage>) {
        let messages = truncate_tail(messages, MAX_CACHED_DIRECT_MESSAGES);
        self.direct_bots.insert(
            bot_id,
            CachedDirectBot {
                updated_at_ms: now_ms(),
                messages,
            },
        );
        prune_map_by_ts(&mut self.direct_bots, MAX_CACHED_DIRECT_BOTS, |v| {
            v.updated_at_ms
        });
    }
}

impl VersionedCache for ChatsCache {
    fn version(&self) -> u32 {
        self.version
    }
    fn set_version(&mut self, version: u32) {
        self.version = version;
    }
    fn touch(&mut self, updated_at_ms: i64) {
        self.updated_at_ms = updated_at_ms;
    }
}

// --- Bucket 3: Spaces ---

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedFileDetail {
    #[serde(default)]
    pub updated_at_ms: i64,
    pub detail: FileDetail,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpacesCache {
    pub version: u32,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<Vec<FolderSpace>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub trees: HashMap<String, SpaceTree>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub presence: HashMap<String, Vec<SpacePresence>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub file_details: HashMap<String, CachedFileDetail>,
}

impl Default for SpacesCache {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            updated_at_ms: 0,
            spaces: None,
            trees: HashMap::new(),
            presence: HashMap::new(),
            file_details: HashMap::new(),
        }
    }
}

pub(crate) fn file_detail_key(space_id: &str, path: &str) -> String {
    format!("{space_id}\0{path}")
}

/// Restores skipped/narrowed fields on a deserialized [`SpaceTree`].
/// `FileKind::Slides`/`Table`/`Office` serialize as coarser server kinds, and
/// `local_owner`/`local_available` are skipped during serialization.
pub(crate) fn restore_hydrated_tree(space_id: &str, tree: &mut SpaceTree) {
    let is_personal = space_id == FolderSpace::PERSONAL_ID;
    for entry in &mut tree.entries {
        entry.kind = entry.kind.of(&entry.path);
        if is_personal {
            entry.local_owner = true;
            entry.local_available = true;
            if entry.device_name.is_none() {
                entry.device_name = Some("This computer".into());
            }
        }
    }
}

pub(crate) fn restore_hydrated_file_detail(detail: &mut FileDetail) {
    detail.file.kind = detail.file.kind.of(&detail.file.path);
}

impl SpacesCache {
    pub fn put_file_detail(&mut self, space_id: &str, path: &str, detail: FileDetail) {
        self.file_details.insert(
            file_detail_key(space_id, path),
            CachedFileDetail {
                updated_at_ms: now_ms(),
                detail,
            },
        );
        prune_map_by_ts(&mut self.file_details, MAX_CACHED_FILE_DETAILS, |v| {
            v.updated_at_ms
        });
    }
}

impl VersionedCache for SpacesCache {
    fn version(&self) -> u32 {
        self.version
    }
    fn set_version(&mut self, version: u32) {
        self.version = version;
    }
    fn touch(&mut self, updated_at_ms: i64) {
        self.updated_at_ms = updated_at_ms;
    }
}

// --- Bucket 4: Brain ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainCache {
    pub version: u32,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<Vec<DerivedRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collisions: Option<Vec<NearCollision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<PinnedInstruction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<BrainChange>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<SkillRecord>>,
}

impl Default for BrainCache {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            updated_at_ms: 0,
            records: None,
            collisions: None,
            pins: None,
            changes: None,
            skills: None,
        }
    }
}

impl VersionedCache for BrainCache {
    fn version(&self) -> u32 {
        self.version
    }
    fn set_version(&mut self, version: u32) {
        self.version = version;
    }
    fn touch(&mut self, updated_at_ms: i64) {
        self.updated_at_ms = updated_at_ms;
    }
}

// --- Bucket 5: Social (Groups, Channels, Routines) ---

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedJsonEntry {
    #[serde(default)]
    pub updated_at_ms: i64,
    pub value: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedChannelDetail {
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub people: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocialCache {
    pub version: u32,
    #[serde(default)]
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups_list: Option<Value>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub group_details: HashMap<String, CachedJsonEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels_list: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked_channel: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub channel_details: HashMap<String, CachedChannelDetail>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub routines: HashMap<String, CachedJsonEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine_skills: Option<Value>,
}

impl Default for SocialCache {
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            updated_at_ms: 0,
            groups_list: None,
            group_details: HashMap::new(),
            channels_list: None,
            picked_channel: None,
            channel_details: HashMap::new(),
            routines: HashMap::new(),
            routine_skills: None,
        }
    }
}

impl SocialCache {
    pub fn put_group_detail(&mut self, group_id: &str, value: Value) {
        self.group_details.insert(
            group_id.to_owned(),
            CachedJsonEntry {
                updated_at_ms: now_ms(),
                value,
            },
        );
        prune_map_by_ts(&mut self.group_details, MAX_CACHED_GROUP_DETAILS, |v| {
            v.updated_at_ms
        });
    }

    pub fn update_channel_detail(
        &mut self,
        channel_id: &str,
        mutate: impl FnOnce(&mut CachedChannelDetail),
    ) {
        let entry = self
            .channel_details
            .entry(channel_id.to_owned())
            .or_default();
        mutate(entry);
        entry.updated_at_ms = now_ms();
        prune_map_by_ts(&mut self.channel_details, MAX_CACHED_CHANNEL_DETAILS, |v| {
            v.updated_at_ms
        });
    }

    pub fn put_routines(&mut self, agent_id: &str, value: Value) {
        self.routines.insert(
            agent_id.to_owned(),
            CachedJsonEntry {
                updated_at_ms: now_ms(),
                value,
            },
        );
        prune_map_by_ts(&mut self.routines, MAX_CACHED_ROUTINES, |v| v.updated_at_ms);
    }
}

impl VersionedCache for SocialCache {
    fn version(&self) -> u32 {
        self.version
    }
    fn set_version(&mut self, version: u32) {
        self.version = version;
    }
    fn touch(&mut self, updated_at_ms: i64) {
        self.updated_at_ms = updated_at_ms;
    }
}

// --- Public bucket accessors ---

pub(crate) fn load_workspace(identity: &ServerIdentity) -> WorkspaceCache {
    workspace_bucket().load(&bucket_path(identity, "workspace.json"))
}

pub(crate) fn update_workspace(
    identity: &ServerIdentity,
    rt: &tokio::runtime::Handle,
    mutate: impl FnOnce(&mut WorkspaceCache),
) {
    workspace_bucket().update(bucket_path(identity, "workspace.json"), rt, mutate);
}

pub(crate) fn load_chats(identity: &ServerIdentity) -> ChatsCache {
    chats_bucket().load(&bucket_path(identity, "chats.json"))
}

pub(crate) fn update_chats(
    identity: &ServerIdentity,
    rt: &tokio::runtime::Handle,
    mutate: impl FnOnce(&mut ChatsCache),
) {
    chats_bucket().update(bucket_path(identity, "chats.json"), rt, mutate);
}

pub(crate) fn load_spaces(identity: &ServerIdentity) -> SpacesCache {
    spaces_bucket().load(&bucket_path(identity, "spaces.json"))
}

pub(crate) fn update_spaces(
    identity: &ServerIdentity,
    rt: &tokio::runtime::Handle,
    mutate: impl FnOnce(&mut SpacesCache),
) {
    spaces_bucket().update(bucket_path(identity, "spaces.json"), rt, mutate);
}

pub(crate) fn load_file_detail(
    identity: &ServerIdentity,
    space_id: &str,
    path: &str,
) -> Option<FileDetail> {
    let mut cache = load_spaces(identity);
    let mut detail = cache
        .file_details
        .remove(&file_detail_key(space_id, path))?
        .detail;
    restore_hydrated_file_detail(&mut detail);
    Some(detail)
}

pub(crate) fn load_brain(identity: &ServerIdentity) -> BrainCache {
    brain_bucket().load(&bucket_path(identity, "brain.json"))
}

pub(crate) fn update_brain(
    identity: &ServerIdentity,
    rt: &tokio::runtime::Handle,
    mutate: impl FnOnce(&mut BrainCache),
) {
    brain_bucket().update(bucket_path(identity, "brain.json"), rt, mutate);
}

pub(crate) fn load_social(identity: &ServerIdentity) -> SocialCache {
    social_bucket().load(&bucket_path(identity, "social.json"))
}

pub(crate) fn update_social(
    identity: &ServerIdentity,
    rt: &tokio::runtime::Handle,
    mutate: impl FnOnce(&mut SocialCache),
) {
    social_bucket().update(bucket_path(identity, "social.json"), rt, mutate);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::spaces::{FileKind, SpaceFile, TreeEntry};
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
    fn all_five_buckets_round_trip_and_use_private_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("client-cache");
        let server = root.join(server_dir_name(&test_identity("a", "https://a.example")));

        let ws = WorkspaceCache {
            agents: Some(vec![
                serde_json::from_value(json!({
                    "id": "main",
                    "name": "Dino",
                }))
                .expect("AgentSummary"),
            ]),
            ..Default::default()
        };
        let ws_path = server.join("workspace.json");
        save_json_to(&ws_path, &ws).expect("save ws");
        assert_eq!(load_json_from::<WorkspaceCache>(&ws_path), ws);

        let mut chats = ChatsCache::default();
        chats.put_conversation(
            "desktop".into(),
            vec![
                serde_json::from_value(json!({
                    "id": "m1",
                    "role": "user",
                    "content": "hello",
                }))
                .expect("ChatMessage"),
            ],
            true,
        );
        let chats_path = server.join("chats.json");
        save_json_to(&chats_path, &chats).expect("save chats");
        assert_eq!(load_json_from::<ChatsCache>(&chats_path), chats);

        let mut spaces = SpacesCache {
            spaces: Some(vec![FolderSpace {
                id: FolderSpace::PERSONAL_ID.into(),
                name: "My Space".into(),
                path: "/tmp/space".into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        spaces.put_file_detail(
            FolderSpace::PERSONAL_ID,
            "notes.md",
            FileDetail {
                pending_check: None,
                file: SpaceFile {
                    id: "f1".into(),
                    space_id: FolderSpace::PERSONAL_ID.into(),
                    path: "notes.md".into(),
                    kind: FileKind::Doc,
                    conversation_id: "c1".into(),
                    group_id: Some("g1".into()),
                },
            },
        );
        let spaces_path = server.join("spaces.json");
        save_json_to(&spaces_path, &spaces).expect("save spaces");
        assert_eq!(load_json_from::<SpacesCache>(&spaces_path), spaces);

        let brain = BrainCache {
            records: Some(vec![DerivedRecord {
                id: "r1".into(),
                text: "Remember concise replies".into(),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let brain_path = server.join("brain.json");
        save_json_to(&brain_path, &brain).expect("save brain");
        assert_eq!(load_json_from::<BrainCache>(&brain_path), brain);

        let mut social = SocialCache {
            groups_list: Some(json!({ "items": [] })),
            picked_channel: Some("ch-1".into()),
            ..Default::default()
        };
        social.put_group_detail("g1", json!({ "messages": [] }));
        social.put_routines("main", json!({ "items": [] }));
        let social_path = server.join("social.json");
        save_json_to(&social_path, &social).expect("save social");
        assert_eq!(load_json_from::<SocialCache>(&social_path), social);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&ws_path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn server_dirs_are_isolated_by_identity() {
        let a = server_dir_name(&test_identity("a", "https://a.example"));
        let b = server_dir_name(&test_identity("b", "https://b.example"));
        assert_ne!(a, b);
    }

    #[test]
    fn restore_hydrated_tree_recovers_narrowed_kinds_and_personal_flags() {
        let raw = SpaceTree {
            space: None,
            entries: vec![
                TreeEntry {
                    path: "deck.slides".into(),
                    kind: FileKind::Canvas,
                    local_available: false,
                    local_owner: false,
                    ..Default::default()
                },
                TreeEntry {
                    path: "sheet.csv".into(),
                    kind: FileKind::Text,
                    ..Default::default()
                },
                TreeEntry {
                    path: "report.xlsx".into(),
                    kind: FileKind::Other,
                    ..Default::default()
                },
            ],
            truncated: false,
        };
        let encoded = serde_json::to_string(&raw).expect("serialize");
        let mut decoded: SpaceTree = serde_json::from_str(&encoded).expect("deserialize");
        assert!(!decoded.entries[0].local_available);

        restore_hydrated_tree(FolderSpace::PERSONAL_ID, &mut decoded);
        assert_eq!(decoded.entries[0].kind, FileKind::Slides);
        assert_eq!(decoded.entries[1].kind, FileKind::Table);
        if cfg!(target_os = "macos") {
            assert_eq!(decoded.entries[2].kind, FileKind::Office);
        }
        assert!(
            decoded
                .entries
                .iter()
                .all(|e| e.local_available && e.local_owner)
        );
        assert_eq!(
            decoded.entries[0].device_name.as_deref(),
            Some("This computer")
        );
    }

    #[test]
    fn lru_pruning_and_truncation_enforce_bounds() {
        let mut chats = ChatsCache::default();
        let many_msgs: Vec<ChatMessage> = (0..(MAX_CACHED_CONVERSATION_MESSAGES + 10))
            .map(|i| {
                serde_json::from_value(json!({
                    "id": format!("m-{i}"),
                    "role": "user",
                    "content": format!("msg {i}"),
                }))
                .expect("ChatMessage")
            })
            .collect();
        chats.put_conversation("latest".into(), many_msgs, true);
        let stored = chats.conversations.get("latest").expect("stored");
        assert_eq!(stored.messages.len(), MAX_CACHED_CONVERSATION_MESSAGES);
        assert_eq!(stored.messages[0].id, "m-10");

        for i in 0..(MAX_CACHED_CONVERSATIONS + 3) {
            chats.conversations.insert(
                format!("c-{i}"),
                CachedConversation {
                    updated_at_ms: i as i64,
                    ..Default::default()
                },
            );
        }
        prune_map_by_ts(&mut chats.conversations, MAX_CACHED_CONVERSATIONS, |v| {
            v.updated_at_ms
        });
        assert_eq!(chats.conversations.len(), MAX_CACHED_CONVERSATIONS);
        assert!(!chats.conversations.contains_key("c-0"));

        let mut ws = WorkspaceCache::default();
        for i in 0..(MAX_CACHED_BOARD_TASK_NOTES + 2) {
            ws.board_task_notes.insert(
                format!("t-{i}"),
                CachedTaskNotes {
                    updated_at_ms: i as i64,
                    items: Vec::new(),
                },
            );
        }
        prune_map_by_ts(&mut ws.board_task_notes, MAX_CACHED_BOARD_TASK_NOTES, |v| {
            v.updated_at_ms
        });
        assert_eq!(ws.board_task_notes.len(), MAX_CACHED_BOARD_TASK_NOTES);

        let mut spaces = SpacesCache::default();
        for i in 0..(MAX_CACHED_FILE_DETAILS + 2) {
            spaces.file_details.insert(
                format!("f-{i}"),
                CachedFileDetail {
                    updated_at_ms: i as i64,
                    detail: FileDetail::default(),
                },
            );
        }
        prune_map_by_ts(&mut spaces.file_details, MAX_CACHED_FILE_DETAILS, |v| {
            v.updated_at_ms
        });
        assert_eq!(spaces.file_details.len(), MAX_CACHED_FILE_DETAILS);

        let mut social = SocialCache::default();
        for i in 0..(MAX_CACHED_GROUP_DETAILS + 2) {
            social.group_details.insert(
                format!("g-{i}"),
                CachedJsonEntry {
                    updated_at_ms: i as i64,
                    value: json!({}),
                },
            );
        }
        prune_map_by_ts(&mut social.group_details, MAX_CACHED_GROUP_DETAILS, |v| {
            v.updated_at_ms
        });
        assert_eq!(social.group_details.len(), MAX_CACHED_GROUP_DETAILS);

        for i in 0..(MAX_CACHED_CHANNEL_DETAILS + 2) {
            social.channel_details.insert(
                format!("ch-{i}"),
                CachedChannelDetail {
                    updated_at_ms: i as i64,
                    ..Default::default()
                },
            );
        }
        prune_map_by_ts(
            &mut social.channel_details,
            MAX_CACHED_CHANNEL_DETAILS,
            |v| v.updated_at_ms,
        );
        assert_eq!(social.channel_details.len(), MAX_CACHED_CHANNEL_DETAILS);

        for i in 0..(MAX_CACHED_ROUTINES + 2) {
            social.routines.insert(
                format!("r-{i}"),
                CachedJsonEntry {
                    updated_at_ms: i as i64,
                    value: json!({}),
                },
            );
        }
        prune_map_by_ts(&mut social.routines, MAX_CACHED_ROUTINES, |v| {
            v.updated_at_ms
        });
        assert_eq!(social.routines.len(), MAX_CACHED_ROUTINES);
    }

    #[test]
    fn corrupt_or_wrong_version_files_return_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing.json");
        assert_eq!(
            load_json_from::<WorkspaceCache>(&missing),
            WorkspaceCache::default()
        );

        let corrupt = dir.path().join("corrupt.json");
        fs::write(&corrupt, "{ broken json").expect("write");
        assert_eq!(
            load_json_from::<ChatsCache>(&corrupt),
            ChatsCache::default()
        );

        let wrong_version = dir.path().join("old.json");
        fs::write(&wrong_version, r#"{"version":999}"#).expect("write");
        assert_eq!(
            load_json_from::<BrainCache>(&wrong_version),
            BrainCache::default()
        );
    }
}
