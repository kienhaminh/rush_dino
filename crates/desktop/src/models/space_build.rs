//! The Build Space page's data (`/api/spaces/build/*`) and its rules: sidebar counts, the
//! project tree, the new session screen, the thread's timeline, the session panel's tabs and the
//! file, diff and process views (docs/features/spaces.md, docs/features/desktop-app.md).

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;

use super::{BotTask, ChatMessage, ChatRole, ConversationState, ConversationUpdates};

// --- Wire types ---

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildTaskCounts {
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub done: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRepo {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    #[serde(default)]
    pub session_count: u32,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildSession {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub base_branch: String,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub mission_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub task_counts: BuildTaskCounts,
    #[serde(default)]
    pub pinned_at: Option<String>,
    #[serde(default)]
    pub active_run_id: Option<String>,
    #[serde(default)]
    pub active_run_state: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

/// A hand-off between bots in the session (`teamMessages`, snake_case on the wire).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BuildAgentMessage {
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildSessionDetail {
    pub session: BuildSession,
    #[serde(default)]
    pub project: Option<BuildRepo>,
    #[serde(default)]
    pub tasks: Vec<BotTask>,
    #[serde(default)]
    pub team_messages: Vec<BuildAgentMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BuildFileChange {
    pub path: String,
    #[serde(default)]
    pub added: Option<u32>,
    #[serde(default)]
    pub deleted: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum BuildChangesStatus {
    Unavailable {
        reason: String,
    },
    #[serde(rename_all = "camelCase")]
    Ready {
        files: Vec<BuildFileChange>,
        #[serde(default)]
        total_files: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildCheck {
    pub name: String,
    #[serde(default)]
    pub workflow: Option<String>,
    pub result: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildReview {
    pub author: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildPullRequest {
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub url: Option<String>,
    pub state: String,
    #[serde(default)]
    pub is_draft: bool,
    #[serde(default)]
    pub mergeable: String,
    #[serde(default)]
    pub head_branch: String,
    #[serde(default)]
    pub base_branch: String,
    #[serde(default)]
    pub checks: Vec<BuildCheck>,
    #[serde(default)]
    pub reviews: Vec<BuildReview>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum BuildPullRequestStatus {
    Unavailable { reason: String },
    None,
    Found { pr: BuildPullRequest },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildGitStatus {
    pub changes: BuildChangesStatus,
    pub pull_request: BuildPullRequestStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BuildFileTree {
    pub files: Vec<String>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BuildFileContent {
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BuildFileDiff {
    pub path: String,
    #[serde(default)]
    pub patch: String,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundProcess {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub command: String,
    pub state: String,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub started_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BackgroundProcessLine {
    pub seq: u64,
    pub stream: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BackgroundProcessLogPage {
    pub process: BackgroundProcess,
    #[serde(default)]
    pub lines: Vec<BackgroundProcessLine>,
    pub next: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub is_git_repo: bool,
    #[serde(default)]
    pub selectable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderBrowseResult {
    pub current_path: String,
    #[serde(default)]
    pub home_path: Option<String>,
    #[serde(default)]
    pub parent_path: Option<String>,
    #[serde(default)]
    pub can_select_current: bool,
    #[serde(default)]
    pub entries: Vec<FolderEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct BuildSessionDisk {
    #[serde(default)]
    pub bytes: u64,
}

// --- Status ---

/// The dot beside a session: none while idle; blue while the team works, amber when it waits
/// on the operator, green when done, red when blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Idle,
    Running,
    Waiting,
    Done,
    Failed,
}

pub fn status_tone(status: &str) -> StatusTone {
    match status {
        "analyzing" | "planning" | "building" | "reviewing" => StatusTone::Running,
        "waiting_user" => StatusTone::Waiting,
        "done" => StatusTone::Done,
        "blocked" => StatusTone::Failed,
        _ => StatusTone::Idle,
    }
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "intake" => "Intake",
        "analyzing" => "Analyzing",
        "planning" => "Planning",
        "building" => "Building",
        "reviewing" => "Reviewing",
        "waiting_user" => "Waiting on you",
        "done" => "Done",
        "blocked" => "Blocked",
        _ => "Idle",
    }
}

/// The sidebar's top row: sessions waiting on the operator, and sessions the team works on.
pub fn sidebar_counts(sessions: &[BuildSession]) -> (usize, usize) {
    let need_you = sessions
        .iter()
        .filter(|s| status_tone(&s.status) == StatusTone::Waiting)
        .count();
    let running = sessions
        .iter()
        .filter(|s| status_tone(&s.status) == StatusTone::Running)
        .count();
    (need_you, running)
}

/// Whether a turn is still running, from the conversation's state or the session's last word.
pub fn run_active(state: Option<&ConversationState>, session: Option<&BuildSession>) -> bool {
    turn_active(state, session.and_then(|s| s.active_run_state.as_deref()))
}

/// Whether a turn is still running: the conversation's active run, else `fallback` (the run
/// state the Space row last saw).
pub fn turn_active(state: Option<&ConversationState>, fallback: Option<&str>) -> bool {
    let live = state
        .and_then(|s| s.active_run.as_ref())
        .map(|run| run.state.clone())
        .or_else(|| fallback.map(str::to_owned));
    live.is_some_and(|state| {
        !matches!(
            state.to_ascii_lowercase().as_str(),
            "completed" | "failed" | "cancelled"
        )
    })
}

// --- Sidebar ---

/// The new session screen's projects: most recently updated first, at most eight.
pub fn recent_projects(repos: &[BuildRepo]) -> Vec<BuildRepo> {
    let mut sorted = repos.to_vec();
    sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    sorted.truncate(8);
    sorted
}

/// A session's title from the first non-empty line of its first prompt, cut at 64 characters.
pub fn session_title_from_prompt(prompt: &str) -> String {
    let Some(first) = prompt.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return "New build session".to_owned();
    };
    if first.chars().count() > 64 {
        format!("{}...", first.chars().take(61).collect::<String>())
    } else {
        first.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedItem {
    Project(BuildRepo),
    Session(Box<BuildSession>),
}

/// Pinned projects and sessions, oldest pin first.
pub fn pinned_items(repos: &[BuildRepo], sessions: &[BuildSession]) -> Vec<PinnedItem> {
    let mut items: Vec<(String, PinnedItem)> = repos
        .iter()
        .filter_map(|r| r.pinned_at.clone().map(|at| (at, PinnedItem::Project(r.clone()))))
        .chain(
            sessions
                .iter()
                .filter_map(|s| s.pinned_at.clone().map(|at| (at, PinnedItem::Session(Box::new(s.clone()))))),
        )
        .collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.into_iter().map(|(_, item)| item).collect()
}

/// One folder of the Projects tree, or `No project` (`repo: None`) for orphaned sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGroup {
    pub repo: Option<BuildRepo>,
    pub sessions: Vec<BuildSession>,
}

/// Projects in the server's order, each with its sessions newest first, then `No project`.
pub fn project_tree(repos: &[BuildRepo], sessions: &[BuildSession]) -> Vec<ProjectGroup> {
    let mut sorted = sessions.to_vec();
    sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut groups: Vec<ProjectGroup> = repos
        .iter()
        .map(|repo| ProjectGroup {
            repo: Some(repo.clone()),
            sessions: sorted
                .iter()
                .filter(|s| s.repo_id.as_deref() == Some(repo.id.as_str()))
                .cloned()
                .collect(),
        })
        .collect();
    let orphans: Vec<BuildSession> = sorted
        .iter()
        .filter(|s| {
            s.repo_id
                .as_deref()
                .is_none_or(|id| !repos.iter().any(|r| r.id == id))
        })
        .cloned()
        .collect();
    if !orphans.is_empty() {
        groups.push(ProjectGroup { repo: None, sessions: orphans });
    }
    groups
}

/// Every session newest first by last update (the Latest view).
pub fn latest_sessions(sessions: &[BuildSession]) -> Vec<BuildSession> {
    let mut sorted = sessions.to_vec();
    sorted.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    sorted
}

/// Search over loaded names: a project matches by name (keeping all its sessions), a session by
/// its title or project name. An empty query keeps everything.
pub fn filter_tree(groups: Vec<ProjectGroup>, query: &str) -> Vec<ProjectGroup> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return groups;
    }
    groups
        .into_iter()
        .filter_map(|mut group| {
            let name_hit = group
                .repo
                .as_ref()
                .is_some_and(|r| r.name.to_lowercase().contains(&q));
            if !name_hit {
                group.sessions.retain(|s| s.title.to_lowercase().contains(&q));
            }
            (name_hit || !group.sessions.is_empty()).then_some(group)
        })
        .collect()
}

pub fn session_matches(session: &BuildSession, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty()
        || session.title.to_lowercase().contains(&q)
        || session
            .project_name
            .as_deref()
            .is_some_and(|p| p.to_lowercase().contains(&q))
}

// --- Thread ---

/// What the operator typed: a Build prompt without the header the server adds for Main.
pub fn operator_text(content: &str) -> &str {
    if let Some(rest) = content.strip_prefix("[Build Session: ")
        && let Some(end) = rest.find(']')
        && !rest[..end].contains('\n')
        && let Some(body) = rest[end + 1..].strip_prefix("\n\n")
    {
        return body;
    }
    content
}

/// Display name for a bot id, Dino and the operator included.
pub fn bot_name(id: &str, names: &HashMap<String, String>) -> String {
    match id {
        "main" => "Dino".to_owned(),
        "operator" | "user" => "You".to_owned(),
        _ => names.get(id).cloned().unwrap_or_else(|| id.to_owned()),
    }
}

/// The thread's chat messages, kept by id and replaced in place by each update.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadMessages {
    pub conversation_id: String,
    pub cursor: Option<String>,
    pub state: Option<ConversationState>,
    pub by_id: BTreeMap<String, ChatMessage>,
}

impl ThreadMessages {
    pub fn new(conversation_id: &str) -> Self {
        Self {
            conversation_id: conversation_id.to_owned(),
            ..Self::default()
        }
    }

    /// Applies a snapshot (replacing everything) or a delta (upserts and removals).
    pub fn apply(&mut self, updates: ConversationUpdates) {
        match updates {
            ConversationUpdates::Snapshot { cursor, messages, state, .. } => {
                self.by_id = messages
                    .into_iter()
                    .map(|m| (m.message.id.clone(), m.message))
                    .collect();
                self.cursor = Some(cursor);
                self.state = state;
            }
            ConversationUpdates::Delta {
                cursor,
                upserts,
                removed_message_ids,
                state,
                ..
            } => {
                for m in upserts {
                    self.by_id.insert(m.message.id.clone(), m.message);
                }
                for id in removed_message_ids {
                    self.by_id.remove(&id);
                }
                self.cursor = Some(cursor);
                if state.is_some() {
                    self.state = state;
                }
            }
        }
    }

    /// The operator's and Dino's visible messages (tool and system turns are steps, not outcomes).
    pub fn chat(&self) -> Vec<&ChatMessage> {
        self.by_id
            .values()
            .filter(|m| matches!(m.role, ChatRole::User | ChatRole::Assistant))
            .filter(|m| !m.content.trim().is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TimelineEntry {
    Chat(ChatMessage),
    /// A team post with its number among the session's posts (`#1`, `#2`, …).
    Post(BuildAgentMessage, usize),
}

impl TimelineEntry {
    fn created_at(&self) -> &str {
        match self {
            Self::Chat(m) => m.created_at.as_deref().unwrap_or(""),
            Self::Post(m, _) => &m.created_at,
        }
    }
}

/// Chat and team posts in time order, posts numbered in their own order.
pub fn timeline(chat: &[&ChatMessage], posts: &[BuildAgentMessage]) -> Vec<TimelineEntry> {
    let mut sorted_posts = posts.to_vec();
    sorted_posts.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let mut entries: Vec<TimelineEntry> = chat
        .iter()
        .map(|m| TimelineEntry::Chat((*m).clone()))
        .chain(
            sorted_posts
                .into_iter()
                .enumerate()
                .map(|(i, p)| TimelineEntry::Post(p, i + 1)),
        )
        .collect();
    entries.sort_by(|a, b| a.created_at().cmp(b.created_at()));
    entries
}

/// The index shown as the Result: Dino's last reply when it is the last entry, comes after at
/// least one team post, and the team is idle.
pub fn result_index(entries: &[TimelineEntry], working: bool) -> Option<usize> {
    if working {
        return None;
    }
    let last = entries.len().checked_sub(1)?;
    let is_dino = matches!(&entries[last], TimelineEntry::Chat(m) if m.role == ChatRole::Assistant);
    let has_post = entries.iter().any(|e| matches!(e, TimelineEntry::Post(..)));
    (is_dino && has_post).then_some(last)
}

pub fn work_items_done(tasks: &[BotTask]) -> usize {
    tasks.iter().filter(|t| t.status == "done").count()
}

/// The proof under the Result and in Overview: the pull request, its checks and its reviews.
pub fn pull_request_facts(pr: &BuildPullRequest) -> Vec<(String, StatusTone)> {
    let mut facts = vec![(
        format!("PR #{} · {} → {}", pr.number, pr.head_branch, pr.base_branch),
        StatusTone::Idle,
    )];
    if !pr.checks.is_empty() {
        let total = pr.checks.len();
        let passed = pr.checks.iter().filter(|c| c.result == "passed").count();
        let failed = pr
            .checks
            .iter()
            .filter(|c| c.result == "failed" || c.result == "cancelled")
            .count();
        facts.push(if passed == total {
            ("Checks passed".to_owned(), StatusTone::Done)
        } else if failed > 0 {
            let s = if failed == 1 { "" } else { "s" };
            (format!("{failed} check{s} failed"), StatusTone::Failed)
        } else {
            (format!("{passed}/{total} checks passed"), StatusTone::Running)
        });
    }
    if pr.reviews.iter().any(|r| r.state == "changes_requested") {
        facts.push(("Changes requested".to_owned(), StatusTone::Failed));
    } else if pr.reviews.iter().any(|r| r.state == "approved") {
        facts.push(("Approved".to_owned(), StatusTone::Done));
    }
    facts
}

/// Why the inspector has no changes or pull request, in the operator's words.
pub fn git_unavailable_text(reason: &str) -> &'static str {
    match reason {
        "no_branch" => "This session works in the project folder, with no branch of its own.",
        "invalid_branch" => "The session branch name is not one git can read safely.",
        "no_folder" => "The project folder is missing.",
        "git_missing" => "git is not installed on this computer.",
        "git_failed" => "git could not read the session branch.",
        "no_github_remote" => "The project's origin is not a GitHub repository.",
        "gh_missing" => "Install the GitHub CLI (gh) to see the pull request.",
        "gh_signed_out" => "Sign in to the GitHub CLI (gh auth login) to see the pull request.",
        "gh_failed" => "The GitHub CLI could not read the pull request.",
        _ => "Not available.",
    }
}

/// The bots that took part: task assignees and both ends of every post, not the operator.
pub fn session_bot_count(tasks: &[BotTask], posts: &[BuildAgentMessage]) -> usize {
    let mut ids: Vec<&str> = tasks
        .iter()
        .filter_map(|t| t.assigned_agent.as_deref())
        .chain(posts.iter().flat_map(|p| [p.from_agent.as_str(), p.to_agent.as_str()]))
        .filter(|id| !matches!(*id, "operator" | "user"))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

/// Bytes on disk as a short size: `512 B`, `3.4 MB`, `12 GB`.
pub fn disk_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 10.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A steer for the running turn carries a fresh idempotency key; the server requires one.
pub fn steering_body(message: &str, run_id: Option<&str>) -> serde_json::Value {
    match run_id {
        Some(run_id) => serde_json::json!({
            "message": message,
            "steering": { "runId": run_id, "requestId": uuid::Uuid::new_v4().to_string() },
        }),
        None => serde_json::json!({ "message": message }),
    }
}

// --- Session panel ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelTab {
    #[default]
    Overview,
    Changes,
    Files,
    Processes,
}

impl PanelTab {
    pub const ALL: [PanelTab; 4] = [Self::Overview, Self::Changes, Self::Files, Self::Processes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Changes => "Changes",
            Self::Files => "Files",
            Self::Processes => "Processes",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    /// `⌃⇧[` / `⌃⇧]`: the previous or next tab, wrapping.
    pub fn step(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let i = self.index();
        Self::ALL[if forward { (i + 1) % n } else { (i + n - 1) % n }]
    }
}

/// The active tab in Build's session panel: one of the four fixed tabs or an opened Office page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivePanelTab {
    Fixed(PanelTab),
    OfficePage(String),
}

impl Default for ActivePanelTab {
    fn default() -> Self {
        Self::Fixed(PanelTab::Overview)
    }
}

/// An Office page currently open as a closable tab after the four fixed Build panel tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenOfficeTab {
    pub page_id: String,
    pub title: String,
}

/// What a panel shortcut does, from the key pressed with Control and Shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelShortcut {
    TabIndex(usize),
    Step(bool),
    CloseTab,
    TogglePanel,
}

pub fn panel_shortcut(key: &str) -> Option<PanelShortcut> {
    match key {
        "1" | "!" => Some(PanelShortcut::TabIndex(0)),
        "2" | "@" => Some(PanelShortcut::TabIndex(1)),
        "3" | "#" => Some(PanelShortcut::TabIndex(2)),
        "4" | "$" => Some(PanelShortcut::TabIndex(3)),
        "5" | "%" => Some(PanelShortcut::TabIndex(4)),
        "6" | "^" => Some(PanelShortcut::TabIndex(5)),
        "7" | "&" => Some(PanelShortcut::TabIndex(6)),
        "8" | "*" => Some(PanelShortcut::TabIndex(7)),
        "9" | "(" => Some(PanelShortcut::TabIndex(8)),
        "[" | "{" => Some(PanelShortcut::Step(false)),
        "]" | "}" => Some(PanelShortcut::Step(true)),
        "w" | "W" => Some(PanelShortcut::CloseTab),
        "." | ">" => Some(PanelShortcut::TogglePanel),
        _ => None,
    }
}

pub fn all_panel_tabs(office_tabs: &[OpenOfficeTab]) -> Vec<ActivePanelTab> {
    PanelTab::ALL
        .into_iter()
        .map(ActivePanelTab::Fixed)
        .chain(
            office_tabs
                .iter()
                .map(|tab| ActivePanelTab::OfficePage(tab.page_id.clone())),
        )
        .collect()
}

pub fn panel_tab_at(index: usize, office_tabs: &[OpenOfficeTab]) -> Option<ActivePanelTab> {
    all_panel_tabs(office_tabs).into_iter().nth(index)
}

pub fn step_panel_tab(
    current: &ActivePanelTab,
    forward: bool,
    office_tabs: &[OpenOfficeTab],
) -> ActivePanelTab {
    let tabs = all_panel_tabs(office_tabs);
    if tabs.is_empty() {
        return ActivePanelTab::default();
    }
    let idx = tabs.iter().position(|t| t == current).unwrap_or(0);
    let next = if forward {
        (idx + 1) % tabs.len()
    } else {
        (idx + tabs.len() - 1) % tabs.len()
    };
    tabs[next].clone()
}

/// How a project file shows in the Files tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Markdown,
    Image,
    Source,
}

pub fn file_kind(path: &str) -> FileKind {
    let ext = extension(path);
    match ext.as_str() {
        "md" | "mdx" | "markdown" => FileKind::Markdown,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "ico" => FileKind::Image,
        _ => FileKind::Source,
    }
}

fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    name.rsplit_once('.').map(|(_, e)| e.to_owned()).unwrap_or_default()
}

/// The highlighter language for a file by name; `None` shows it plain.
pub fn language_for(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    if name == "dockerfile" || name.ends_with(".dockerfile") {
        return Some("dockerfile");
    }
    Some(match extension(path).as_str() {
        "sh" | "bash" | "zsh" => "bash",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" => "cpp",
        "css" => "css",
        "scss" => "scss",
        "diff" | "patch" => "diff",
        "go" => "go",
        "html" | "svg" | "xml" => "html",
        "ini" | "toml" => "toml",
        "java" => "java",
        "js" | "jsx" | "cjs" | "mjs" => "javascript",
        "json" => "json",
        "kt" | "kts" => "kotlin",
        "md" | "mdx" | "markdown" => "markdown",
        "py" => "python",
        "rb" => "ruby",
        "rs" => "rust",
        "sql" => "sql",
        "swift" => "swift",
        "ts" => "typescript",
        "tsx" => "tsx",
        "yaml" | "yml" => "yaml",
        _ => return None,
    })
}

/// The project's Markdown files, `README.md` first, then top-level guides, then `docs/…`.
pub fn doc_files(files: &[String]) -> Vec<String> {
    let rank = |path: &str| {
        let lower = path.to_lowercase();
        if lower == "readme.md" {
            0
        } else if !lower.contains('/') {
            1
        } else if lower.starts_with("docs/") {
            2
        } else {
            3
        }
    };
    let mut docs: Vec<String> = files
        .iter()
        .filter(|f| file_kind(f) == FileKind::Markdown)
        .cloned()
        .collect();
    docs.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    docs
}

/// One row of the file tree: a folder or a file at a depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub folder: bool,
}

/// The visible rows of the nested tree: folders first, then files, each by name; a folder's
/// children show only while it is in `open`.
pub fn tree_rows(files: &[String], open: &std::collections::HashSet<String>) -> Vec<TreeRow> {
    #[derive(Default)]
    struct Node {
        children: BTreeMap<(bool, String), Node>,
    }
    let mut root = Node::default();
    for file in files {
        let parts: Vec<&str> = file.split('/').filter(|p| !p.is_empty()).collect();
        let mut node = &mut root;
        for (i, part) in parts.iter().enumerate() {
            let is_file = i == parts.len() - 1;
            // `false` sorts first, so folders come before files.
            node = node.children.entry((is_file, (*part).to_owned())).or_default();
        }
    }
    fn walk(node: &Node, prefix: &str, depth: usize, open: &std::collections::HashSet<String>, out: &mut Vec<TreeRow>) {
        for ((is_file, name), child) in &node.children {
            let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            out.push(TreeRow { path: path.clone(), name: name.clone(), depth, folder: !is_file });
            if !is_file && open.contains(&path) {
                walk(child, &path, depth + 1, open, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root, "", 0, open, &mut out);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Hunk,
    Add,
    Del,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

/// The lines of a unified diff from its first hunk on, numbered on both sides.
pub fn parse_patch(patch: &str) -> Vec<DiffLine> {
    let mut lines = Vec::new();
    let (mut old, mut new, mut in_hunk) = (0u32, 0u32, false);
    for raw in patch.split('\n') {
        if let Some((o, n)) = hunk_starts(raw) {
            old = o;
            new = n;
            in_hunk = true;
            lines.push(DiffLine { kind: DiffLineKind::Hunk, text: raw.to_owned(), old_line: None, new_line: None });
            continue;
        }
        if raw.starts_with("diff --git") {
            in_hunk = false;
            continue;
        }
        if !in_hunk || raw.starts_with('\\') {
            continue;
        }
        let line = |kind, text: &str, old_line, new_line| DiffLine { kind, text: text.to_owned(), old_line, new_line };
        if let Some(text) = raw.strip_prefix('+') {
            lines.push(line(DiffLineKind::Add, text, None, Some(new)));
            new += 1;
        } else if let Some(text) = raw.strip_prefix('-') {
            lines.push(line(DiffLineKind::Del, text, Some(old), None));
            old += 1;
        } else if let Some(text) = raw.strip_prefix(' ') {
            lines.push(line(DiffLineKind::Context, text, Some(old), Some(new)));
            old += 1;
            new += 1;
        }
    }
    lines
}

fn hunk_starts(raw: &str) -> Option<(u32, u32)> {
    let rest = raw.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let first = |s: &str| s.split(',').next()?.parse::<u32>().ok();
    Some((first(old)?, first(new)?))
}

/// "12 KB" / "1.2 MB" for a file size.
pub fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

// --- Process output ---

/// The theme colour an ANSI basic colour maps to; resolved to a token by the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiColor {
    /// Index 0–7 of the basic palette: black, red, green, yellow, blue, magenta, cyan, white.
    Basic(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnsiSegment {
    pub text: String,
    pub fg: Option<AnsiColor>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
}

/// One line of process output as styled runs; only SGR codes are kept, every other escape is
/// dropped. Inverse swaps nothing on a log line, so it shows as bold.
pub fn parse_ansi(line: &str) -> Vec<AnsiSegment> {
    let mut out: Vec<AnsiSegment> = Vec::new();
    let mut style = AnsiSegment::default();
    let mut text = String::new();
    let mut chars = line.chars().peekable();
    let flush = |text: &mut String, style: &AnsiSegment, out: &mut Vec<AnsiSegment>| {
        if !text.is_empty() {
            out.push(AnsiSegment { text: std::mem::take(text), ..style.clone() });
        }
    };
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            text.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                chars.next();
                let mut params = String::new();
                let mut final_byte = None;
                for p in chars.by_ref() {
                    if ('@'..='~').contains(&p) {
                        final_byte = Some(p);
                        break;
                    }
                    params.push(p);
                }
                if final_byte == Some('m') {
                    flush(&mut text, &style, &mut out);
                    apply_sgr(&mut style, &params);
                }
            }
            Some(']') => {
                // OSC: up to BEL or ESC \.
                chars.next();
                while let Some(p) = chars.next() {
                    if p == '\u{7}' {
                        break;
                    }
                    if p == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    flush(&mut text, &style, &mut out);
    out
}

fn apply_sgr(style: &mut AnsiSegment, params: &str) {
    let codes: Vec<u32> = if params.is_empty() {
        vec![0]
    } else {
        params.split(';').map(|p| p.parse().unwrap_or(0)).collect()
    };
    let mut i = 0;
    while i < codes.len() {
        match codes[i] {
            0 => *style = AnsiSegment::default(),
            1 | 7 => style.bold = true,
            2 => style.dim = true,
            3 => style.italic = true,
            4 => style.underline = true,
            22 => {
                style.bold = false;
                style.dim = false;
            }
            23 => style.italic = false,
            24 => style.underline = false,
            27 => style.bold = false,
            c @ 30..=37 => style.fg = Some(AnsiColor::Basic((c - 30) as u8)),
            c @ 90..=97 => style.fg = Some(AnsiColor::Basic((c - 90) as u8)),
            39 => style.fg = None,
            38 => {
                if codes.get(i + 1) == Some(&5) {
                    style.fg = codes.get(i + 2).and_then(|&n| color_256(n));
                    i += 2;
                } else if codes.get(i + 1) == Some(&2) {
                    let byte = |k: usize| codes.get(i + k).and_then(|&v| u8::try_from(v).ok());
                    if let (Some(r), Some(g), Some(b)) = (byte(2), byte(3), byte(4)) {
                        style.fg = Some(AnsiColor::Rgb(r, g, b));
                    }
                    i += 4;
                }
            }
            48 => {
                // Background colours are not drawn on a log; skip their arguments.
                i += match codes.get(i + 1) {
                    Some(5) => 2,
                    Some(2) => 4,
                    _ => 0,
                };
            }
            _ => {}
        }
        i += 1;
    }
}

fn color_256(n: u32) -> Option<AnsiColor> {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match n {
        0..=15 => Some(AnsiColor::Basic((n % 8) as u8)),
        16..=231 => {
            let k = (n - 16) as usize;
            Some(AnsiColor::Rgb(CUBE[k / 36], CUBE[(k / 6) % 6], CUBE[k % 6]))
        }
        232..=255 => {
            let level = (8 + (n - 232) * 10) as u8;
            Some(AnsiColor::Rgb(level, level, level))
        }
        _ => None,
    }
}

/// "who · since 14:02 · running" style subtitle facts for a process row.
pub fn process_state_label(process: &BackgroundProcess) -> String {
    match process.state.as_str() {
        "running" => "Running".to_owned(),
        "killed" => "Stopped".to_owned(),
        _ => match process.exit_code {
            Some(0) => "Exited".to_owned(),
            Some(code) => format!("Exited {code}"),
            None => "Exited".to_owned(),
        },
    }
}

/// Whether a create refusal asks the operator to review the project's `.git` first.
pub fn needs_review(code: Option<&str>) -> bool {
    code == Some("project_needs_review")
}

/// Whether a delete refusal is the worktree holding work its branch does not.
pub fn needs_force_delete(status: Option<u16>, code: Option<&str>) -> bool {
    status == Some(409) && code == Some("worktree_has_changes")
}

/// Whether a source names a GitHub repository rather than a local folder.
pub fn is_github_url(source: &str) -> bool {
    let s = source.trim();
    s.starts_with("https://github.com/") || s.starts_with("git@github.com:")
}

/// "14:02" today, "26 Nov 14:02" another day, in local time; the raw value when it does not parse.
pub fn clock_time(iso: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return iso.to_owned();
    };
    let local = parsed.with_timezone(&chrono::Local);
    if local.date_naive() == now.date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%-d %b %H:%M").to_string()
    }
}

// --- Open questions ---

/// How the thread answers one of Dino's open questions.
#[derive(Debug, Clone, PartialEq)]
pub enum QuestionShape {
    /// One choice among options; each click answers.
    Choice { name: String, multi: bool, options: Vec<(String, String)> },
    /// One typed answer for the first field.
    Text { name: String, label: String },
}

pub fn question_shape(request: &super::InputRequest) -> QuestionShape {
    use super::InputFieldType as T;
    let field = request.payload.spec.fields.first();
    match field {
        Some(f) if matches!(f.field_type, T::Select | T::Multiselect | T::Radio) && !f.options.is_empty() => {
            QuestionShape::Choice {
                name: f.name.clone(),
                multi: f.field_type == T::Multiselect,
                options: f.options.iter().map(|o| (o.label.clone(), o.value.clone())).collect(),
            }
        }
        Some(f) => QuestionShape::Text { name: f.name.clone(), label: f.label.clone() },
        None => QuestionShape::Text { name: "answer".to_owned(), label: String::new() },
    }
}

/// The values submitted for an answer, keyed by the field's name.
pub fn question_values(request: &super::InputRequest, answer: &str) -> serde_json::Value {
    match question_shape(request) {
        QuestionShape::Choice { name, multi: true, .. } => serde_json::json!({ name: [answer] }),
        QuestionShape::Choice { name, .. } | QuestionShape::Text { name, .. } => {
            serde_json::json!({ name: answer })
        }
    }
}

#[cfg(test)]
#[path = "space_build_tests.rs"]
mod tests;

/// The composer hint: steering a running turn, a message to the open session, or a new session.
pub fn composer_placeholder(has_session: bool, run_active: bool) -> &'static str {
    match (has_session, run_active) {
        (true, true) => "Steer the active build run…",
        (true, false) => "Describe what to build, fix, or refactor…",
        _ => "Describe a task or ask a question",
    }
}

/// The New project dialog's folder filter: entries whose name contains the term, ignoring
/// case; a blank term keeps them all.
pub fn filter_folders<'a>(entries: &'a [FolderEntry], term: &str) -> Vec<&'a FolderEntry> {
    let term = term.trim().to_lowercase();
    entries.iter().filter(|e| term.is_empty() || e.name.to_lowercase().contains(&term)).collect()
}

/// `GET /api/spaces/build/sessions/:id/overview`: the Overview's Running, progress and threads
/// (docs/features/spaces.md, Threads and progress). Every count comes from the server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildOverview {
    #[serde(default)]
    pub running: Vec<OverviewRunning>,
    #[serde(default)]
    pub progress: BuildProgress,
    #[serde(default)]
    pub threads: Vec<BuildThread>,
    #[serde(default)]
    pub other: Option<ThreadGroup>,
}

impl BuildOverview {
    /// Whether the session has tasks or threads; without either the blocks are not shown.
    pub fn has_work(&self) -> bool {
        self.progress.total > 0 || !self.threads.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewRunning {
    pub id: String,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub assigned_agent: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildProgress {
    #[serde(default)]
    pub done: u32,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub review: u32,
    #[serde(default)]
    pub blocked: u32,
    #[serde(default)]
    pub threads_open: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildThread {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub position: i64,
    #[serde(flatten)]
    pub group: ThreadGroup,
}

/// What a thread and Other share: a state read from its tasks, the counts and the tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadGroup {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub done: u32,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub tasks: Vec<ThreadTask>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTask {
    pub id: String,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub assigned_agent: Option<String>,
}

/// The line under "X of Y tasks done": review, blocked and open threads, each only when present.
pub fn progress_line(p: &BuildProgress) -> String {
    let mut parts = Vec::new();
    if p.review > 0 {
        parts.push(format!("{} in review", p.review));
    }
    if p.blocked > 0 {
        parts.push(format!("{} blocked", p.blocked));
    }
    if p.threads_open > 0 {
        let noun = if p.threads_open == 1 { "thread" } else { "threads" };
        parts.push(format!("{} {noun} open", p.threads_open));
    }
    parts.join(" · ")
}

/// A thread's bar: its done share of its tasks; an empty thread's bar is empty.
pub fn thread_fraction(done: u32, total: u32) -> f32 {
    if total == 0 { 0.0 } else { (done as f32 / total as f32).clamp(0.0, 1.0) }
}

pub fn thread_state_label(state: &str) -> &'static str {
    match state {
        "moving" => "Moving",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Not started",
    }
}
