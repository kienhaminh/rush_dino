//! Board tasks, attention items and bot Telegram status for the chat inspector's Work and
//! Communication sections (`/api/tasks`, `/api/attention`, `/api/agents/:id/telegram`), and the
//! Board page's rules: columns, sidebar views, filter, names, card meta and the dialog's links.

use serde::{Deserialize, Serialize};

use super::AgentSummary;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub origin_group_id: Option<String>,
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default)]
    pub space_id: Option<String>,
    #[serde(default)]
    pub space_name: Option<String>,

    #[serde(deserialize_with = "read_task_status")]
    pub status: String,
    #[serde(default)]
    pub assigned_agent: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub keep: bool,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub merged_prs: Vec<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub confirmed_by: Option<String>,
    #[serde(default)]
    pub confirmed_at: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub expected_proof: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub areas: Vec<String>,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub wait: Option<BotTaskWait>,
    #[serde(default)]
    pub comment_count: usize,
    #[serde(default)]
    pub needs_operator_reply: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBotTaskPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assigned_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTaskWait {
    pub state: String,
    pub reason: String,
    pub waiting_for: String,
    #[serde(default)]
    pub answered: bool,
    #[serde(default)]
    pub review_id: Option<String>,
    #[serde(default)]
    pub dependency_id: Option<String>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotTaskListResponse {
    pub items: Vec<BotTask>,
    #[serde(default)]
    pub purged: PurgedStats,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgedStats {
    pub today: usize,
    pub last7: usize,
    pub last30: usize,
    pub all: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRetentionPolicy {
    pub archive_days: i64,
    pub trim_days: i64,
    pub delete_days: i64,
}

impl Default for TaskRetentionPolicy {
    fn default() -> Self {
        Self {
            archive_days: 7,
            trim_days: 90,
            delete_days: 180,
        }
    }
}

// Decode older servers at the wire boundary. A peer wait is still work in progress.
pub(crate) fn read_task_status<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<String, D::Error> {
    let status = String::deserialize(de)?;
    Ok(match status.as_str() {
        "backlog" => "todo".into(),
        "review" | "blocked" | "waiting" => "in_progress".into(),
        "done" => "completed".into(),
        _ => status,
    })
}

fn default_note_kind() -> String {
    "comment".to_owned()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTaskNote {
    pub id: String,
    pub task_id: String,
    pub author: String,
    pub body: String,
    pub created_at: String,
    #[serde(default)]
    pub seen_at: Option<String>,
    #[serde(default = "default_note_kind")]
    pub kind: String,
    #[serde(default)]
    pub reply_to_note_id: Option<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotTaskNotesResponse {
    #[serde(default)]
    pub items: Vec<BotTaskNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionItem {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttentionResponse {
    #[serde(default)]
    pub items: Vec<AttentionItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTelegramStatus {
    pub state: String,
    #[serde(default)]
    pub bot_username: Option<String>,
}

/// Leading mark of a Work row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkMark {
    /// In progress.
    Running,
    /// Needs operator input.
    Waiting,
    /// Still to do.
    Todo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkItem {
    pub id: String,
    pub title: String,
    pub mark: WorkMark,
    pub status: String,
}

/// Show only this bot's assignments. To-do order follows the server queue.
pub fn work_items(
    tasks: &[BotTask],
    agent_id: &str,
    agent: Option<&AgentSummary>,
) -> Vec<WorkItem> {
    let mut open: Vec<&BotTask> = tasks
        .iter()
        .filter(|t| t.status != "completed")
        .filter(|t| {
            t.assigned_agent.as_deref().is_some_and(|owner| {
                owner == agent_id || agent.is_some_and(|a| a.matches_id(owner))
            })
        })
        .collect();
    open.sort_by_key(|t| {
        (
            status_rank(&t.status),
            priority_rank(&t.priority),
            t.position,
            t.created_at.as_str(),
        )
    });
    open.into_iter()
        .map(|t| WorkItem {
            id: t.id.clone(),
            title: t.title.clone(),
            mark: match t.status.as_str() {
                "in_progress" => WorkMark::Running,
                "needs_you" => WorkMark::Waiting,
                _ => WorkMark::Todo,
            },
            status: t.board_stage().to_owned(),
        })
        .collect()
}

fn completed_at(task: &BotTask) -> &str {
    task.completed_at.as_deref().unwrap_or(&task.updated_at)
}

fn status_rank(status: &str) -> u8 {
    match status {
        "in_progress" => 0,
        "todo" => 1,
        "needs_you" => 2,
        _ => 3,
    }
}

fn priority_rank(priority: &str) -> u8 {
    match priority {
        "urgent" => 0,
        "high" => 1,
        "medium" => 2,
        _ => 3,
    }
}

/// Board column label for a task status.
pub fn task_status_label(status: &str) -> &'static str {
    match status {
        "todo" => "To do",
        "in_progress" => "In progress",
        "needs_you" => "Needs you",
        "completed" => "Completed",
        _ => "Unknown",
    }
}

impl BotTask {
    pub fn active_wait(&self) -> Option<&BotTaskWait> {
        self.wait.as_ref().filter(|w| {
            matches!(self.status.as_str(), "in_progress" | "needs_you")
                && matches!(w.state.as_str(), "waiting" | "overdue")
        })
    }

    /// The server owns status transitions. A dependency is metadata on an active card.
    pub fn board_stage(&self) -> &str {
        &self.status
    }
}

pub use task_status_label as task_status_detail_label;

/// Telegram row status line (web `BotCommunication`).
pub fn telegram_summary(status: Option<&BotTelegramStatus>) -> String {
    let username = status
        .and_then(|s| s.bot_username.as_deref())
        .filter(|u| !u.is_empty());
    match (status.map(|s| s.state.as_str()), username) {
        (Some("connected"), Some(user)) => format!("Connected as @{user}"),
        (Some("pairing"), Some(user)) => format!("Waiting to pair (@{user})"),
        (Some("disconnected"), Some(user)) => format!("Off (@{user})"),
        (Some("connected"), None) => "Connected".to_owned(),
        (Some("pairing"), None) => "Waiting to pair".to_owned(),
        (Some("error"), _) => "Connection error".to_owned(),
        _ => "Chat with this bot".to_owned(),
    }
}

// ---------------------------------------------------------------------------------------------
// Board page: read-only columns, sidebar views, the search filter, card meta and the dialog.
// ---------------------------------------------------------------------------------------------

/// One Board column: the statuses it holds, its label, empty-state hint, and dot tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardColumn {
    pub statuses: &'static [&'static str],
    pub label: &'static str,
    pub hint: &'static str,
    pub tone: BoardDotTone,
}

impl BoardColumn {
    pub fn matches(&self, status: &str) -> bool {
        self.statuses.contains(&status)
    }
}

/// Board columns in display order. Archival is independent of completion.
pub const BOARD_COLUMNS: [BoardColumn; 4] = [
    BoardColumn {
        statuses: &["todo"],
        label: "To do",
        hint: "Queued for a bot",
        tone: BoardDotTone::Queued,
    },
    BoardColumn {
        statuses: &["in_progress"],
        label: "In progress",
        hint: "Active bot work",
        tone: BoardDotTone::Running,
    },
    BoardColumn {
        statuses: &["needs_you"],
        label: "Needs you",
        hint: "Awaiting your review or input",
        tone: BoardDotTone::NeedsYou,
    },
    BoardColumn {
        statuses: &["completed"],
        label: "Completed",
        hint: "Finished tasks",
        tone: BoardDotTone::Done,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardPriority {
    Urgent,
    High,
    Medium,
    Low,
}

impl BoardPriority {
    /// Reads a task's priority; anything unknown reads as the server default, medium.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "urgent" => Self::Urgent,
            "high" => Self::High,
            "low" => Self::Low,
            _ => Self::Medium,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Urgent => "Urgent",
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
        }
    }

    /// Lit signal bars (of three): one per step above low; urgent fills all three like high.
    #[cfg(test)]
    pub fn bar_level(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High | Self::Urgent => 3,
        }
    }
}

/// A status dot's tone. Work not yet started is a hollow ring, active work uses accent,
/// operator requests use amber attention and completed tasks use success.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardDotTone {
    Queued,
    Idle,
    Running,
    NeedsYou,
    Done,
}

pub fn board_status_tone(status: &str) -> BoardDotTone {
    match status {
        "todo" => BoardDotTone::Queued,
        "in_progress" => BoardDotTone::Running,
        "needs_you" => BoardDotTone::NeedsYou,
        "completed" => BoardDotTone::Done,
        _ => BoardDotTone::Idle,
    }
}

/// System linkage prefixes (`space-file:<file id>`, …) that are never shown as labels. The
/// old Space prefixes stay listed: tasks made before folder Spaces still carry them.
const INTERNAL_LABEL_PREFIXES: [&str; 17] = [
    "space-file",
    "build",
    "build-thread",
    "research",
    "office",
    "design",
    "mission",
    "session",
    "space",
    "run",
    "loop",
    "room",
    "team-room",
    "group",
    "thread",
    "channel",
    "chat",
];

fn label_prefix(label: &str) -> Option<&str> {
    label.trim().split_once(':').map(|(prefix, _)| prefix)
}

fn is_internal_label(label: &str) -> bool {
    label_prefix(label).is_some_and(|prefix| {
        INTERNAL_LABEL_PREFIXES
            .iter()
            .any(|p| p.eq_ignore_ascii_case(prefix))
    })
}

/// Hide internal routing labels in cards and search.
pub(crate) fn board_visible_labels(labels: &[String]) -> Vec<&str> {
    labels
        .iter()
        .map(String::as_str)
        .filter(|label| !is_internal_label(label))
        .collect()
}

/// Display name for an assignee or author: Dino, You (the operator), a bot's name, else the id.
pub fn board_agent_name(id: &str, agents: &[AgentSummary]) -> String {
    if id == "operator" {
        "You".to_owned()
    } else {
        super::agent_display_name(id, agents).to_owned()
    }
}

/// A task's assignee; an empty one counts as unassigned.
pub fn board_assignee(task: &BotTask) -> Option<&str> {
    task.assigned_agent.as_deref().filter(|id| !id.is_empty())
}

/// Compact reference for display and search. All actions still use the complete server id.
pub fn task_key(task: &BotTask) -> String {
    format!("RD-{}", task.id.chars().take(8).collect::<String>())
}

/// The sidebar view the Board shows: every task, or the checked bots'.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum BoardScope {
    #[default]
    All,
    /// Tasks assigned to any of these bot ids: never empty, sorted, no repeats.
    Bots(Vec<String>),
}

impl BoardScope {
    /// The view for one bot.
    pub fn bot(id: impl Into<String>) -> Self {
        BoardScope::Bots(vec![id.into()])
    }

    /// Whether this bot's row is checked.
    pub fn has_bot(&self, id: &str) -> bool {
        matches!(self, BoardScope::Bots(ids) if ids.iter().any(|b| b == id))
    }

    /// Clicking a bot row checks or unchecks that bot, keeping the other checked bots. From
    /// All it starts a new bot view; unchecking the last bot goes back to All.
    pub fn toggle_bot(&self, id: &str) -> Self {
        let mut ids = match self {
            BoardScope::Bots(ids) => ids.clone(),
            _ => Vec::new(),
        };
        if let Some(at) = ids.iter().position(|b| b == id) {
            ids.remove(at);
        } else {
            ids.push(id.to_owned());
            ids.sort();
        }
        if ids.is_empty() {
            BoardScope::All
        } else {
            BoardScope::Bots(ids)
        }
    }
}

/// What the Board shows: the chosen sidebar view, narrowed by the search text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardFilter {
    pub search: String,
    pub scope: BoardScope,
    pub status: Option<&'static str>,
    pub priority: Option<BoardPriority>,
    pub group: Option<String>,
    pub space: Option<String>,
    pub unassigned: bool,
}

impl BoardFilter {
    pub fn is_active(&self) -> bool {
        !self.search.trim().is_empty()
            || self.scope != BoardScope::All
            || self.status.is_some()
            || self.priority.is_some()
            || self.space.is_some()
            || self.group.is_some()
            || self.unassigned
    }

    /// The task is in the chosen view, and the search is a case-insensitive substring of its
    /// title, description or a visible label.
    pub fn matches(&self, task: &BotTask) -> bool {
        let in_view = match &self.scope {
            BoardScope::All => true,
            BoardScope::Bots(ids) => {
                board_assignee(task).is_some_and(|a| ids.iter().any(|b| b == a))
            }
        };
        if !in_view
            || (self.unassigned && board_assignee(task).is_some())
            || self.status.is_some_and(|s| task.board_stage() != s)
            || self
                .priority
                .is_some_and(|p| BoardPriority::parse(&task.priority) != p)
            || self
                .group
                .as_ref()
                .is_some_and(|id| task.origin_group_id.as_ref() != Some(id))
            || self
                .space
                .as_ref()
                .is_some_and(|id| task.space_id.as_ref() != Some(id))
        {
            return false;
        }
        let term = self.search.trim().to_lowercase();
        if term.is_empty() {
            return true;
        }
        task.id.to_lowercase().contains(&term)
            || task_key(task).to_lowercase().contains(&term)
            || task.title.to_lowercase().contains(&term)
            || task.description.to_lowercase().contains(&term)
            || board_visible_labels(&task.labels)
                .iter()
                .any(|label| label.to_lowercase().contains(&term))
    }
}

/// Filtered tasks per [`BOARD_COLUMNS`] entry, each column in board (`position`) order. Tasks
/// that are archived or have unknown statuses are left out.
pub fn board_columns<'a>(
    tasks: &'a [BotTask],
    filter: &BoardFilter,
) -> [Vec<&'a BotTask>; BOARD_COLUMNS.len()] {
    let mut columns: [Vec<&BotTask>; BOARD_COLUMNS.len()] = Default::default();
    for task in tasks
        .iter()
        .filter(|t| t.archived_at.is_none() && filter.matches(t))
    {
        if let Some(index) = BOARD_COLUMNS
            .iter()
            .position(|c| c.matches(task.board_stage()))
        {
            columns[index].push(task);
        }
    }
    for column in &mut columns {
        column.sort_by_key(|t| t.position);
    }
    columns
}

/// The Board sidebar's views with their task counts (tasks on a column only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardSidebar {
    pub all: usize,
    /// Bot ids: Dino, the peer bots by name, then any other assignee.
    pub bots: Vec<(String, usize)>,
}

/// The sidebar's views. The chosen view keeps its row even when it no longer has tasks.
pub fn board_sidebar(
    tasks: &[BotTask],
    agents: &[AgentSummary],
    selected: &BoardScope,
    archived: bool,
) -> BoardSidebar {
    let on_board: Vec<&BotTask> = tasks
        .iter()
        .filter(|t| {
            t.archived_at.is_some() == archived
                && BOARD_COLUMNS.iter().any(|c| c.matches(t.board_stage()))
        })
        .collect();
    let count = |scope: &BoardScope| {
        let filter = BoardFilter {
            search: String::new(),
            scope: scope.clone(),
            ..Default::default()
        };
        on_board.iter().filter(|t| filter.matches(t)).count()
    };

    let mut peers: Vec<&AgentSummary> = agents.iter().filter(|a| !a.is_main()).collect();
    peers.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut bot_ids: Vec<String> = std::iter::once(
        agents
            .iter()
            .find(|a| a.is_main())
            .map_or("main", |a| a.id.as_str())
            .to_owned(),
    )
    .chain(peers.into_iter().map(|a| a.id.clone()))
    .collect();
    let mut others: Vec<String> = on_board
        .iter()
        .filter_map(|t| board_assignee(t))
        .filter(|id| !bot_ids.iter().any(|b| b == id))
        .map(str::to_owned)
        .collect();
    if let BoardScope::Bots(ids) = selected {
        others.extend(ids.iter().filter(|id| !bot_ids.contains(id)).cloned());
    }
    others.sort();
    others.dedup();
    bot_ids.extend(others);

    BoardSidebar {
        all: on_board.len(),
        bots: bot_ids
            .into_iter()
            .map(|id| {
                let n = count(&BoardScope::bot(id.clone()));
                (id, n)
            })
            .collect(),
    }
}

/// What an empty column says: its hint, or that the filter matched nothing in it.
pub fn board_empty_column_text(column: &BoardColumn, filter: &BoardFilter) -> &'static str {
    if filter.is_active() {
        "No matching tasks"
    } else {
        column.hint
    }
}

/// How the dialog shows a task's expected proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardProof {
    None,
    /// A link to a pull (or merge) request, with its number.
    PullRequest {
        url: String,
        number: u64,
    },
    Link(String),
    Text(String),
}

/// A bare `http(s)://…` URL with no whitespace is a link (a pull request when its path names
/// one); other text is shown as is.
pub fn board_expected_proof(value: Option<&str>) -> BoardProof {
    let Some(text) = value.map(str::trim).filter(|t| !t.is_empty()) else {
        return BoardProof::None;
    };
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    match rest {
        Some(rest) if !rest.is_empty() && !rest.chars().any(char::is_whitespace) => {
            match pull_request_number(rest) {
                Some(number) => BoardProof::PullRequest {
                    url: text.to_owned(),
                    number,
                },
                None => BoardProof::Link(text.to_owned()),
            }
        }
        _ => BoardProof::Text(text.to_owned()),
    }
}

/// Path words that name a pull or merge request (GitHub, Bitbucket, GitLab).
const PULL_REQUEST_SEGMENTS: [&str; 4] = ["pull", "pulls", "pull-requests", "merge_requests"];

/// The only hosts whose links show as "PR #n". A bot can write any proof URL, so any other
/// host stays a plain link with its full address.
const PULL_REQUEST_HOSTS: [&str; 3] = ["github.com", "gitlab.com", "bitbucket.org"];

/// The number after a pull request word in a URL's path (`host/…/pull/482/…`).
fn pull_request_number(host_and_path: &str) -> Option<u64> {
    let path = host_and_path.split(['?', '#']).next()?;
    let mut parts = path.split('/');
    let host = parts.next()?.to_ascii_lowercase();
    if !PULL_REQUEST_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let segments: Vec<&str> = parts.collect();
    segments.windows(2).find_map(|pair| {
        PULL_REQUEST_SEGMENTS
            .contains(&pair[0])
            .then(|| pair[1].parse().ok())
            .flatten()
    })
}

/// The end of a card's footer: a done task's completion time in `now`'s zone (the time
/// today, the weekday within the past week, else the date); otherwise its pull request number.
pub fn board_card_meta<Tz: chrono::TimeZone>(
    task: &BotTask,
    now: &chrono::DateTime<Tz>,
) -> Option<String>
where
    Tz::Offset: std::fmt::Display,
{
    if task.status != "completed" {
        return match board_expected_proof(task.expected_proof.as_deref()) {
            BoardProof::PullRequest { number, .. } => Some(format!("#{number}")),
            _ => None,
        };
    }
    let at = chrono::DateTime::parse_from_rfc3339(completed_at(task).trim())
        .ok()?
        .with_timezone(&now.timezone());
    let days = (now.date_naive() - at.date_naive()).num_days();
    let format = match days {
        0 => "%H:%M",
        1..=6 => "%a",
        _ => "%b %-d",
    };
    Some(at.format(format).to_string())
}

/// What the Board body shows: loading until the first load, then an error over the columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardLoad {
    Loading,
    Error(String),
    Ready,
}

pub fn board_load_state(loaded: bool, error: Option<&str>) -> BoardLoad {
    match (loaded, error) {
        (false, _) => BoardLoad::Loading,
        (true, Some(err)) => BoardLoad::Error(err.to_owned()),
        (true, None) => BoardLoad::Ready,
    }
}

/// The dialog's task, read from the live list so it follows updates and closes when it is gone.
pub fn board_open_task<'a>(tasks: &'a [BotTask], id: Option<&str>) -> Option<&'a BotTask> {
    let id = id?;
    tasks.iter().find(|t| t.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, status: &str, agent: Option<&str>, completed: Option<&str>) -> BotTask {
        BotTask {
            id: id.to_owned(),
            title: format!("Task {id}"),
            status: status.to_owned(),
            assigned_agent: agent.map(str::to_owned),
            updated_at: "2026-11-01T00:00:00Z".to_owned(),
            completed_at: completed.map(str::to_owned),
            ..Default::default()
        }
    }

    #[test]
    fn main_queue_accepts_both_main_ids_and_excludes_unassigned_and_peer_work() {
        let mut main = agent("main-uuid", "Dino");
        main.is_main = true;
        let tasks = vec![
            task("old", "completed", Some("main"), None),
            task("check", "needs_you", Some("main"), None),
            task("todo", "todo", Some("main"), None),
            task("run", "in_progress", Some("main-uuid"), None),
            task("stuck", "needs_you", None, None),
            task("theirs", "in_progress", Some("builder"), None),
        ];
        let items = work_items(&tasks, "main", Some(&main));
        let ids: Vec<_> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["run", "todo", "check"]);
    }

    #[test]
    fn peer_bot_lists_only_its_own_open_tasks_and_urgent_comes_first() {
        let mut low = task("low", "todo", Some("builder"), None);
        low.priority = "low".to_owned();
        let mut urgent = task("urgent", "todo", Some("builder"), None);
        urgent.priority = "urgent".to_owned();
        let tasks = vec![
            low,
            urgent,
            task("theirs", "in_progress", Some("reviewer"), None),
            task("nobody", "in_progress", None, None),
            task(
                "finished",
                "completed",
                Some("builder"),
                Some("2026-11-03T00:00:00Z"),
            ),
        ];
        let ids: Vec<_> = work_items(&tasks, "builder", None)
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, ["urgent", "low"]);
    }

    #[test]
    fn queue_tracks_reassignment_and_breaks_priority_ties_like_autopull() {
        let mut tasks = vec![
            task("newer", "todo", Some("pm"), None),
            task("older", "todo", Some("pm"), None),
            task("question", "needs_you", Some("pm"), None),
        ];
        tasks[0].created_at = "2026-12-02".into();
        tasks[1].created_at = "2026-12-01".into();
        let queue = |tasks: &[BotTask], bot| {
            work_items(tasks, bot, None)
                .into_iter()
                .map(|t| t.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(queue(&tasks, "pm"), ["older", "newer", "question"]);
        tasks[1].assigned_agent = Some("dev".into());
        assert_eq!(queue(&tasks, "pm"), ["newer", "question"]);
        assert_eq!(queue(&tasks, "dev"), ["older"]);
    }

    #[test]
    fn telegram_summary_follows_connection_state() {
        let status = |state: &str, user: Option<&str>| BotTelegramStatus {
            state: state.to_owned(),
            bot_username: user.map(str::to_owned),
        };
        assert_eq!(
            telegram_summary(Some(&status("connected", Some("dino_bot")))),
            "Connected as @dino_bot"
        );
        assert_eq!(
            telegram_summary(Some(&status("pairing", Some("dino_bot")))),
            "Waiting to pair (@dino_bot)"
        );
        assert_eq!(
            telegram_summary(Some(&status("disconnected", Some("dino_bot")))),
            "Off (@dino_bot)"
        );
        assert_eq!(telegram_summary(None), "Chat with this bot");
    }

    fn board_task(id: &str, status: &str, position: i64) -> BotTask {
        BotTask {
            id: id.to_owned(),
            title: format!("Task {id}"),
            status: status.to_owned(),
            priority: "medium".to_owned(),
            position,
            ..Default::default()
        }
    }

    #[test]
    fn wait_metadata_is_optional_and_preserves_the_expected_participant() {
        let old: BotTask = serde_json::from_value(serde_json::json!({
            "id": "old", "title": "Old", "status": "review"
        }))
        .unwrap();
        assert!(old.wait.is_none());
        assert_eq!(old.status, "in_progress");
        let waiting: BotTask = serde_json::from_value(serde_json::json!({
            "id": "waiting", "title": "Waiting", "status": "blocked",
            "assignedAgent": "builder", "wait": {"state": "overdue", "reason": "Review",
                "waitingFor": "reviewer", "dependencyId": "old", "dueAt": "2026-12-14T00:00:00Z"}
        }))
        .unwrap();
        assert_eq!(waiting.wait.as_ref().unwrap().waiting_for, "reviewer");
        assert_eq!(waiting.wait.unwrap().state, "overdue");
    }

    fn agent(id: &str, name: &str) -> AgentSummary {
        serde_json::from_value(serde_json::json!({ "id": id, "name": name })).unwrap()
    }

    #[test]
    fn roster_lists_reports_under_their_manager() {
        let mut agents = vec![
            agent("main", "Dino"),
            agent("pm", "Pam"),
            agent("dev", "Ada"),
            agent("qa", "Quinn"),
            agent("writer", "Bea"),
            agent("intern", "Ike"),
        ];
        agents[2].reports_to = Some("pm".to_owned());
        agents[3].reports_to = Some("pm".to_owned());
        agents[5].reports_to = Some("dev".to_owned());
        let peers: Vec<&AgentSummary> = agents.iter().filter(|a| !a.is_main()).collect();
        let order: Vec<(&str, usize)> = crate::models::team_order(&agents, &peers)
            .into_iter()
            .map(|(a, d)| (a.id.as_str(), d))
            .collect();
        assert_eq!(
            order,
            vec![
                ("writer", 1),
                ("pm", 1),
                ("dev", 2),
                ("intern", 3),
                ("qa", 2)
            ]
        );
        let below = crate::models::bots_below(&agents, "pm");
        assert_eq!(below.len(), 3);
        assert!(below.contains("intern") && !below.contains("pm"));
        assert_eq!(crate::models::bots_below(&agents, "main").len(), 5);
    }

    #[test]
    fn board_reads_retention_and_evidence_and_defaults_older_responses() {
        let response: BotTaskListResponse = serde_json::from_value(serde_json::json!({
            "items": [{
                "id":"a", "title":"Release", "status":"completed", "keep":true,
                "archivedAt":"2026-04-03", "summary":"Shipped", "confirmedBy":"lead",
                "confirmedAt":"2026-04-01", "evidence":["https://github.com/org/repo/pull/2"],
                "mergedPrs":["https://github.com/org/repo/pull/2"]
            }],
            "purged":{"today":1,"last7":2,"last30":3,"all":4}
        }))
        .unwrap();
        let task = &response.items[0];
        assert_eq!(task.archived_at.as_deref(), Some("2026-04-03"));
        assert!(task.keep);
        assert_eq!(task.confirmed_by.as_deref(), Some("lead"));
        assert_eq!(task.merged_prs, ["https://github.com/org/repo/pull/2"]);
        assert_eq!(task.evidence, task.merged_prs);
        assert_eq!(response.purged.last7, 2);
        let legacy: BotTaskListResponse = serde_json::from_value(serde_json::json!({
            "items":[{"id":"b","title":"Old","status":"done"}]
        }))
        .unwrap();
        assert_eq!(legacy.purged, PurgedStats::default());
        assert_eq!(legacy.items[0].board_stage(), "completed");
        assert_eq!(
            crate::models::team_thread::work_items_done(&legacy.items),
            1
        );
        assert_eq!(legacy.items[0].archived_at, None);
        assert_eq!(
            serde_json::to_value(TaskRetentionPolicy::default()).unwrap(),
            serde_json::json!({"archiveDays":7,"trimDays":90,"deleteDays":180})
        );
    }

    #[test]
    fn bot_task_reads_the_full_server_row() {
        let task: BotTask = serde_json::from_value(serde_json::json!({
            "id": "t1",
            "title": "Ship it",
            "description": "Cut the release",
            "status": "review",
            "priority": "urgent",
            "assignedAgent": "builder",
            "position": 3,
            "expectedProof": "https://example.com/pr/1",
            "labels": ["release"],
            "createdBy": "main",
            "createdAt": "2026-11-03T14:05:00Z",
            "updatedAt": "2026-11-03T15:00:00Z"
        }))
        .unwrap();
        assert_eq!(task.priority, "urgent");
        assert_eq!(task.position, 3);
        assert_eq!(task.labels, ["release"]);
        assert_eq!(task.created_by, "main");
        assert_eq!(
            task.expected_proof.as_deref(),
            Some("https://example.com/pr/1")
        );
        assert_eq!(task.completed_at, None);
    }

    #[test]
    fn internal_linkage_labels_are_hidden() {
        let labels: Vec<String> = [
            "build:3e8379",
            "space-file:f1",
            " Session:abc",
            "release",
            "spaces:x",
            "Run:1",
            "ui",
        ]
        .iter()
        .map(|l| (*l).to_owned())
        .collect();
        assert_eq!(board_visible_labels(&labels), ["release", "spaces:x", "ui"]);
    }

    #[test]
    fn display_names_cover_dino_you_peers_and_unknown_ids() {
        let agents = vec![agent("builder", "Builder")];
        assert_eq!(board_agent_name("main", &agents), "Dino");
        let renamed = vec![agent("main", "Rex")];
        assert_eq!(board_agent_name("main", &renamed), "Rex");
        assert_eq!(board_agent_name("operator", &agents), "You");
        assert_eq!(board_agent_name("builder", &agents), "Builder");
        assert_eq!(board_agent_name("ghost", &agents), "ghost");
    }

    fn labelled(id: &str, status: &str, agent: Option<&str>, labels: &[&str]) -> BotTask {
        BotTask {
            assigned_agent: agent.map(str::to_owned),
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            ..board_task(id, status, 0)
        }
    }

    #[test]
    fn filter_matches_the_chosen_view_and_the_search() {
        let mut task = labelled("a", "todo", Some("builder"), &["Desktop", "build:123"]);
        task.title = "Fix SSE reconnect".to_owned();
        task.description = "Cursor resets".to_owned();

        let mut filter = BoardFilter::default();
        assert!(!filter.is_active());
        assert!(filter.matches(&task));

        filter.scope = BoardScope::bot("builder");
        assert!(filter.is_active());
        assert!(filter.matches(&task));
        filter.scope = BoardScope::bot("reviewer");
        assert!(!filter.matches(&task));
        filter.scope = BoardScope::bot("reviewer").toggle_bot("builder");
        assert!(filter.matches(&task), "any checked bot's task shows");
        // An empty assignee is nobody's.
        task.assigned_agent = Some(String::new());
        filter.scope = BoardScope::bot(String::new());
        assert!(!filter.matches(&task));

        task.assigned_agent = Some("builder".to_owned());
        filter.scope = BoardScope::bot("builder");
        for (term, hit) in [
            ("sse", true),
            ("CURSOR", true),
            ("desk", true),
            ("123", false),
            ("  ", true),
        ] {
            filter.search = term.to_owned();
            assert_eq!(filter.matches(&task), hit, "search {term:?}");
        }

        filter.scope = BoardScope::All;
        filter.search = "  ".to_owned();
        assert!(!filter.is_active(), "a blank search is no filter");
    }

    #[test]
    fn sidebar_counts_every_bot() {
        let agents = vec![
            agent("reviewer", "Reviewer"),
            agent("main", "Dino"),
            agent("builder", "builder two"),
            agent("architect", "Architect"),
        ];
        let tasks = vec![
            labelled("1", "todo", Some("builder"), &["build:s1"]),
            labelled("2", "completed", Some("builder"), &["build:s2", "office:p"]),
            labelled("3", "in_progress", Some("main"), &["research:e1"]),
            labelled("4", "needs_you", Some("ghost"), &[]),
            labelled("5", "in_progress", None, &[]),
            BotTask {
                archived_at: Some("2026-01-01".into()),
                ..labelled("6", "completed", Some("builder"), &["design:d"])
            },
        ];
        let sidebar = board_sidebar(&tasks, &agents, &BoardScope::All, false);
        assert_eq!(sidebar.all, 5);
        assert_eq!(
            board_sidebar(&tasks, &agents, &BoardScope::All, true).all,
            1
        );
        let rows = |rows: &[(String, usize)]| {
            rows.iter()
                .map(|(id, n)| format!("{id} {n}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&sidebar.bots),
            [
                "main 1",
                "architect 0",
                "builder 2",
                "reviewer 0",
                "ghost 1"
            ]
        );
    }

    #[test]
    fn bot_rows_check_and_uncheck_several_bots() {
        let scope = BoardScope::All.toggle_bot("reviewer").toggle_bot("builder");
        assert_eq!(
            scope,
            BoardScope::Bots(vec!["builder".to_owned(), "reviewer".to_owned()])
        );
        assert!(scope.has_bot("builder") && scope.has_bot("reviewer"));
        let scope = scope.toggle_bot("builder");
        assert_eq!(scope, BoardScope::bot("reviewer"));
        assert_eq!(
            scope.toggle_bot("reviewer"),
            BoardScope::All,
            "none checked is All"
        );
    }

    // Failure case: the chosen view's row vanishes once its last task moves away, leaving an
    // empty board with nothing chosen in the sidebar.
    #[test]
    fn the_chosen_view_keeps_its_row_without_tasks() {
        let tasks = vec![labelled("1", "todo", None, &["build:s1"])];
        let sidebar = board_sidebar(&tasks, &[], &BoardScope::bot("gone"), false);
        assert!(sidebar.bots.contains(&("gone".to_owned(), 0)));
    }

    #[test]
    fn columns_group_by_status_in_position_order_without_reordering_input() {
        let tasks = vec![
            board_task("b2", "todo", 2),
            board_task("r", "in_progress", 0),
            board_task("question", "needs_you", 1),
            board_task("b0", "todo", 0),
            BotTask {
                archived_at: Some("2026-01-01".into()),
                ..board_task("old", "completed", 0)
            },
            board_task("d", "completed", 5),
            board_task("b1", "todo", 1),
        ];
        let columns = board_columns(&tasks, &BoardFilter::default());
        let ids = |i: usize| columns[i].iter().map(|t| t.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids(0), ["b0", "b1", "b2"]);
        assert_eq!(ids(1), ["r"]);
        assert_eq!(ids(2), ["question"]);
        assert_eq!(ids(3), ["d"]);
        assert_eq!(tasks[0].id, "b2");

        let statuses: Vec<_> = BOARD_COLUMNS
            .iter()
            .map(|c| (c.statuses, c.label, c.hint, c.tone))
            .collect();
        assert_eq!(
            statuses,
            [
                (
                    &["todo"][..],
                    "To do",
                    "Queued for a bot",
                    BoardDotTone::Queued
                ),
                (
                    &["in_progress"][..],
                    "In progress",
                    "Active bot work",
                    BoardDotTone::Running
                ),
                (
                    &["needs_you"][..],
                    "Needs you",
                    "Awaiting your review or input",
                    BoardDotTone::NeedsYou
                ),
                (
                    &["completed"][..],
                    "Completed",
                    "Finished tasks",
                    BoardDotTone::Done
                ),
            ]
        );
        assert_eq!(task_status_label("todo"), "To do");
        assert_eq!(task_status_label("in_progress"), "In progress");
        assert_eq!(task_status_label("needs_you"), "Needs you");
        assert_eq!(task_status_label("completed"), "Completed");
    }

    #[test]
    fn dot_tone_rings_queued_work_and_marks_running_and_done() {
        assert_eq!(board_status_tone("todo"), BoardDotTone::Queued);
        assert_eq!(board_status_tone("in_progress"), BoardDotTone::Running);
        assert_eq!(board_status_tone("needs_you"), BoardDotTone::NeedsYou);
        assert_eq!(board_status_tone("completed"), BoardDotTone::Done);
        assert_eq!(board_status_tone("other"), BoardDotTone::Idle);
    }

    #[test]
    fn priorities_parse_label_and_fill_bars() {
        let all = [
            BoardPriority::Urgent,
            BoardPriority::High,
            BoardPriority::Medium,
            BoardPriority::Low,
        ];
        let labels: Vec<_> = all.iter().map(|p| p.label()).collect();
        assert_eq!(labels, ["Urgent", "High", "Medium", "Low"]);
        let bars: Vec<_> = all.iter().map(|p| p.bar_level()).collect();
        assert_eq!(bars, [3, 3, 2, 1]);
        assert_eq!(BoardPriority::parse("URGENT"), BoardPriority::Urgent);
        assert_eq!(BoardPriority::parse("low"), BoardPriority::Low);
        assert_eq!(BoardPriority::parse(""), BoardPriority::Medium);
    }

    #[test]
    fn expected_proof_is_a_link_only_for_a_bare_http_url() {
        assert_eq!(board_expected_proof(None), BoardProof::None);
        assert_eq!(board_expected_proof(Some("   ")), BoardProof::None);
        assert_eq!(
            board_expected_proof(Some(" https://example.com/report ")),
            BoardProof::Link("https://example.com/report".to_owned())
        );
        assert_eq!(
            board_expected_proof(Some("http://a")),
            BoardProof::Link("http://a".to_owned())
        );
        for text in [
            "https://",
            "see https://github.com/x/y/pull/1",
            "https://x.com and more",
            "ftp://x",
            "Tests pass",
        ] {
            assert_eq!(
                board_expected_proof(Some(text)),
                BoardProof::Text(text.to_owned()),
                "{text}"
            );
        }
    }

    #[test]
    fn a_pull_or_merge_request_link_carries_its_number() {
        let pr = |url: &str| match board_expected_proof(Some(url)) {
            BoardProof::PullRequest { url, number } => Some((url, number)),
            _ => None,
        };
        assert_eq!(
            pr("https://github.com/rushdino/rushdino/pull/482"),
            Some((
                "https://github.com/rushdino/rushdino/pull/482".to_owned(),
                482
            ))
        );
        assert_eq!(
            pr("https://github.com/o/r/pull/7/files").map(|p| p.1),
            Some(7)
        );
        assert_eq!(
            pr("https://gitlab.com/o/r/-/merge_requests/31").map(|p| p.1),
            Some(31)
        );
        for not_pr in [
            "https://github.com/o/r/issues/4",
            "https://github.com/o/r/pull/new",
            "https://example.com/pull",
            "https://pull/12",
            // Another host would show as "PR #1" and hide where a click goes.
            "https://evil.example/o/r/pull/1",
            "https://github.com.evil.example/o/r/pull/1",
            "https://github.com@evil.example/o/r/pull/1",
        ] {
            assert_eq!(pr(not_pr), None, "{not_pr}");
        }
        assert_eq!(
            board_expected_proof(Some("https://evil.example/o/r/pull/1")),
            BoardProof::Link("https://evil.example/o/r/pull/1".to_owned())
        );
    }

    #[test]
    fn card_meta_shows_when_done_else_the_pull_request() {
        // 2026-11-04 is a Wednesday; the zone is UTC+7.
        let zone = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-04T10:00:00+07:00")
            .unwrap()
            .with_timezone(&zone);
        let done = |at: Option<&str>, updated: &str| BotTask {
            completed_at: at.map(str::to_owned),
            updated_at: updated.to_owned(),
            expected_proof: Some("https://github.com/o/r/pull/9".to_owned()),
            ..board_task("d", "completed", 0)
        };
        let meta = |task: &BotTask| board_card_meta(task, &now);
        // Today in the local zone, though yesterday in UTC.
        assert_eq!(
            meta(&done(Some("2026-11-03T20:30:00Z"), "")).as_deref(),
            Some("03:30")
        );
        // Late yesterday is yesterday, though under 24 hours ago.
        assert_eq!(
            meta(&done(Some("2026-11-03T16:00:00Z"), "")).as_deref(),
            Some("Tue")
        );
        assert_eq!(
            meta(&done(Some("2026-11-02T09:00:00Z"), "")).as_deref(),
            Some("Mon")
        );
        assert_eq!(
            meta(&done(Some("2026-10-28T09:00:00Z"), "")).as_deref(),
            Some("Oct 28")
        );
        // No completion time: when it last changed.
        assert_eq!(
            meta(&done(None, "2026-11-04T01:00:00Z")).as_deref(),
            Some("08:00")
        );
        assert_eq!(meta(&done(None, "not a date")), None);

        let open = |proof: Option<&str>| BotTask {
            expected_proof: proof.map(str::to_owned),
            ..board_task("o", "in_progress", 0)
        };
        assert_eq!(
            meta(&open(Some("https://github.com/o/r/pull/482"))).as_deref(),
            Some("#482")
        );
        assert_eq!(meta(&open(Some("https://example.com/report"))), None);
        assert_eq!(meta(&open(Some("Tests pass"))), None);
        assert_eq!(meta(&open(None)), None);
    }

    #[test]
    fn load_state_shows_loading_then_error_over_content() {
        assert_eq!(board_load_state(false, None), BoardLoad::Loading);
        assert_eq!(
            board_load_state(true, Some("timed out")),
            BoardLoad::Error("timed out".to_owned())
        );
        assert_eq!(board_load_state(true, None), BoardLoad::Ready);
    }

    #[test]
    fn open_task_follows_the_live_row() {
        let mut tasks = vec![board_task("a", "todo", 0)];
        assert_eq!(
            board_open_task(&tasks, Some("a")).map(|t| t.id.as_str()),
            Some("a")
        );
        tasks[0].title = "Renamed".to_owned();
        assert_eq!(
            board_open_task(&tasks, Some("a")).map(|t| t.title.as_str()),
            Some("Renamed")
        );
        tasks.clear();
        assert_eq!(board_open_task(&tasks, Some("a")), None);
        assert_eq!(board_open_task(&tasks, None), None);
    }

    // Failure case: a filter that matches nothing leaves the columns saying what they hold,
    // as if the board were empty.
    #[test]
    fn an_empty_column_says_the_filter_matched_nothing() {
        let column = &BOARD_COLUMNS[0];
        assert_eq!(
            board_empty_column_text(column, &BoardFilter::default()),
            column.hint
        );
        let filter = BoardFilter {
            search: "zzz".to_owned(),
            ..Default::default()
        };
        assert_eq!(
            board_empty_column_text(column, &filter),
            "No matching tasks"
        );
        let filter = BoardFilter {
            scope: BoardScope::bot("builder"),
            ..Default::default()
        };
        assert_eq!(
            board_empty_column_text(column, &filter),
            "No matching tasks"
        );
    }

    #[test]
    fn peer_waits_and_stale_mentions_do_not_override_server_status() {
        let mut task = board_task("k", "in_progress", 1);
        task.wait = Some(BotTaskWait {
            state: "overdue".into(),
            waiting_for: "reviewer".into(),
            ..Default::default()
        });
        assert!(task.active_wait().is_some());
        assert_eq!(task.board_stage(), "in_progress");
        task.status = "needs_you".into();
        assert_eq!(task.board_stage(), "needs_you");
        task.status = "completed".into();
        task.needs_operator_reply = true;
        assert_eq!(task.board_stage(), "completed");
        assert!(task.active_wait().is_none());
    }

    #[test]
    fn task_notes_response_deserializes() {
        let parsed: BotTaskNotesResponse = serde_json::from_value(serde_json::json!({
            "items": [{
                "id": "n1",
                "taskId": "t1",
                "author": "mica",
                "body": "Two options ready; confirm direction.",
                "createdAt": "2026-12-17T01:00:00Z",
                "seenAt": null
            }]
        }))
        .expect("task notes deserialize");
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].author, "mica");
        assert_eq!(parsed.items[0].task_id, "t1");
    }
}
